using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

internal static class ClipboardGuard
{
    [DllImport("user32.dll")]
    private static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")]
    private static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll")]
    private static extern bool CloseClipboard();
    [DllImport("user32.dll")]
    private static extern bool EmptyClipboard();
    [DllImport("user32.dll")]
    private static extern IntPtr SetClipboardData(uint format, IntPtr memory);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateWindowEx(uint extendedStyle, string className, string title,
        uint style, int x, int y, int width, int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr parameter);
    [DllImport("user32.dll")]
    private static extern bool DestroyWindow(IntPtr handle);
    [DllImport("kernel32.dll")]
    private static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
    [DllImport("kernel32.dll")]
    private static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")]
    private static extern bool GlobalUnlock(IntPtr memory);
    [DllImport("kernel32.dll")]
    private static extern IntPtr GlobalFree(IntPtr memory);

    private static string Run(StreamReader input, StreamWriter output)
    {
        string[] header = (input.ReadLine() ?? "").Split(' ');
        if (header[0] != "clipboard") return "unavailable";
        if (header.Length == 1) return GetClipboardSequenceNumber().ToString();
        uint expected;
        long expires;
        if (header.Length != 3 || !UInt32.TryParse(header[1], out expected) || expected == 0 ||
            !Int64.TryParse(header[2], out expires)) return "unavailable";

        DateTime deadline = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddMilliseconds(expires);
        byte[] data = Convert.FromBase64String(input.ReadLine());
        if (data.Length == 0 || data.Length % 2 != 0) return "unavailable";
        for (int i = 0; i < data.Length; i += 2)
            if (data[i] == 0 && data[i + 1] == 0) return "unavailable";

        // GMEM_MOVEABLE | GMEM_ZEROINIT，末尾多留一个 UTF-16 终止符。
        IntPtr memory = GlobalAlloc(0x42, new UIntPtr((uint)data.Length + 2));
        if (memory == IntPtr.Zero) return "unavailable";
        try
        {
            IntPtr buffer = GlobalLock(memory);
            if (buffer == IntPtr.Zero) return "unavailable";
            try { Marshal.Copy(data, 0, buffer, data.Length); }
            finally { GlobalUnlock(memory); }

            // OpenClipboard(NULL) 后清空会丢失所有者。仅用消息句柄，不创建可见窗口或启动消息循环。
            IntPtr messageOnly = new IntPtr(-3); // HWND_MESSAGE
            const uint WS_CHILD = 0x40000000;
            IntPtr owner = CreateWindowEx(0, "STATIC", null, WS_CHILD, 0, 0, 0, 0,
                messageOnly, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
            if (owner == IntPtr.Zero) return "unavailable";
            try
            {
                output.WriteLine("ready");
                if (input.ReadLine() != "commit" || !OpenClipboard(owner)) return "unavailable";
                try
                {
                    // 先排他打开再取序号，不在持锁期间等待宿主，也不读取剪贴板内容。
                    uint current = GetClipboardSequenceNumber();
                    if (current == 0 || DateTime.UtcNow >= deadline) return "unavailable";
                    if (current != expected) return "changed";
                    const uint CF_UNICODETEXT = 13;
                    if (!EmptyClipboard() || SetClipboardData(CF_UNICODETEXT, memory) == IntPtr.Zero)
                        return "unavailable";
                    memory = IntPtr.Zero; // 交由系统释放。
                    return "copied";
                }
                finally { CloseClipboard(); }
            }
            finally { DestroyWindow(owner); }
        }
        finally { if (memory != IntPtr.Zero) GlobalFree(memory); }
    }

    private static int Main()
    {
        try
        {
            using (StreamReader input = new StreamReader(Console.OpenStandardInput(), Encoding.ASCII))
            using (StreamWriter output = new StreamWriter(Console.OpenStandardOutput(), Encoding.ASCII))
            {
                output.AutoFlush = true;
                output.WriteLine(Run(input, output));
                return 0;
            }
        }
        catch { return 1; } // 管道中断或输入无效时由宿主按无法安全复制处理。
    }
}
