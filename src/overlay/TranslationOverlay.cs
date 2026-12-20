using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

internal static class TranslationOverlay
{
    [DllImport("user32.dll")]
    private static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")]
    private static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")]
    private static extern IntPtr MonitorFromPoint(Point point, uint flags);
    [DllImport("shcore.dll")]
    private static extern int GetDpiForMonitor(IntPtr monitor, int type, out uint x, out uint y);

    private static float scale;
    private static bool chinese;
    private static readonly Color Background = Color.FromArgb(23, 30, 43);
    private static readonly Color Mint = Color.FromArgb(137, 233, 207);
    private static readonly Color Ink = Color.FromArgb(248, 250, 254);

    private static int Px(int value) { return (int)Math.Round(value * scale); }
    private static string Local(string zh, string en) { return chinese ? zh : en; }
    private static Font Face(int size) { return new Font("Microsoft YaHei UI", size * scale, FontStyle.Regular, GraphicsUnit.Pixel); }

    private static float MonitorScale(Point cursor)
    {
        try
        {
            uint x, y;
            if (GetDpiForMonitor(MonitorFromPoint(cursor, 2), 0, out x, out y) == 0)
                return x / 96f;
        }
        catch (DllNotFoundException) {}
        catch (EntryPointNotFoundException) {}
        using (Graphics screen = Graphics.FromHwnd(IntPtr.Zero)) return screen.DpiX / 96f;
    }

    private static string Field(StreamReader input)
    {
        return Encoding.UTF8.GetString(Convert.FromBase64String(input.ReadLine())).Replace('\0', '\uFFFD');
    }

    [STAThread]
    private static int Main()
    {
        try
        {
            using (StreamReader input = new StreamReader(Console.OpenStandardInput(), Encoding.ASCII))
            {
                string[] header = input.ReadLine().Split(' ');
                int duration = int.Parse(header[1]);
                chinese = header[2] == "zh";
                string caption = Field(input).Replace('\r', ' ').Replace('\n', ' ');
                string translation = Field(input);
                string source = Field(input);

                // 父进程被强制结束时没有卸载回调，管道断开也要关闭固定窗。
                System.Threading.Thread watcher = new System.Threading.Thread(delegate()
                {
                    try { input.Read(); }
                    catch (IOException) {}
                    Environment.Exit(0);
                });
                watcher.IsBackground = true;
                watcher.Start();

                try { SetProcessDpiAwarenessContext(new IntPtr(-4)); }
                catch (EntryPointNotFoundException) { SetProcessDPIAware(); }
                Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                Point cursor = Cursor.Position;
                scale = MonitorScale(cursor);
                Rectangle work = Screen.FromPoint(cursor).WorkingArea;
                using (Form window = header[0] == "reader"
                    ? Reader(work, caption, translation, source)
                    : new Strip(work, cursor, header[0], duration, caption, translation))
                {
                    window.Shown += delegate
                    {
                        window.Refresh();
                        using (Stream output = Console.OpenStandardOutput())
                        {
                            output.WriteByte(1);
                            output.Flush();
                        }
                    };
                    Application.Run(window);
                }
            }
            return 0;
        }
        catch (Exception)
        {
            // 启动失败由宿主兜底，不在日志或异常弹窗中输出正文。
            return 1;
        }
    }

    private sealed class Strip : Form
    {
        private const int WS_EX_NOACTIVATE = 0x08000000, WS_EX_TOOLWINDOW = 0x80;
        private const int WS_EX_LAYERED = 0x80000, WS_EX_TRANSPARENT = 0x20;

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool SetLayeredWindowAttributes(IntPtr hwnd, uint key, byte alpha, uint flags);

        protected override bool ShowWithoutActivation { get { return true; } }

        protected override CreateParams CreateParams
        {
            get
            {
                CreateParams parameters = base.CreateParams;
                // 分层窗口和透明命中测试一起使用，鼠标交给下层应用，键盘焦点始终不动。
                parameters.ExStyle |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT;
                return parameters;
            }
        }

        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            if (!SetLayeredWindowAttributes(Handle, 0, 248, 2)) throw new InvalidOperationException();
        }

        private readonly Font titleFace = Face(13);
        private readonly Font bodyFace = Face(19);
        private readonly Timer timer = new Timer();
        private readonly string title;
        private readonly string text;
        private readonly Rectangle body;

        public Strip(Rectangle work, Point cursor, string position, int duration, string caption, string translation)
        {
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = false;
            TopMost = true;
            DoubleBuffered = true;
            BackColor = Background;

            int gap = Px(16);
            int maxWidth = Math.Min(Px(640), work.Width - 4 * gap);
            int maxHeight = Math.Min(Px(185), work.Height / 3);
            text = translation.Length > 2048 ? translation.Substring(0, 2048) + "…" : translation;
            using (Graphics graphics = Graphics.FromHwnd(IntPtr.Zero))
            {
                SizeF measured = graphics.MeasureString(text, bodyFace, maxWidth);
                title = String.IsNullOrWhiteSpace(caption) ? "LuxTranslate" : caption;
                if (duration == 0) title = Local("固定", "Pinned") + "  ·  " + title;
                if (translation.Length > 2048 || measured.Height > maxHeight)
                    title = Local("节选", "Excerpt") + "  ·  " + title;
                int titleWidth = (int)Math.Ceiling(graphics.MeasureString(title, titleFace).Width) + Px(16);
                int width = measured.Height > Px(34) ? maxWidth : (int)Math.Ceiling(measured.Width) + Px(3);
                width = Math.Min(maxWidth, Math.Max(Math.Max(width, titleWidth), Px(142)));
                body = new Rectangle(gap, Px(37), width, Math.Min(maxHeight, (int)Math.Ceiling(measured.Height) + Px(2)));
            }

            int w = body.Width + 2 * gap;
            int h = body.Bottom + Px(14);
            int x = work.Left + (work.Width - w) / 2;
            int y = position == "top" ? work.Top + Px(28) : work.Bottom - h - Px(36);
            if (position == "cursor")
            {
                x = Math.Max(work.Left + gap, Math.Min(cursor.X - w / 2, work.Right - w - gap));
                y = cursor.Y + Px(30);
                if (y + h > work.Bottom - gap) y = Math.Max(work.Top + gap, cursor.Y - h - gap);
            }
            Bounds = new Rectangle(x, y, w, h);
            using (GraphicsPath shape = new GraphicsPath())
            {
                int d = Px(24);
                shape.AddArc(0, 0, d, d, 180, 90);
                shape.AddArc(w - d, 0, d, d, 270, 90);
                shape.AddArc(w - d, h - d, d, d, 0, 90);
                shape.AddArc(0, h - d, d, d, 90, 90);
                shape.CloseFigure();
                Region = new Region(shape);
            }
            if (duration > 0)
            {
                timer.Interval = duration;
                timer.Tick += delegate { Close(); };
                Shown += delegate { timer.Start(); };
            }
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            Graphics graphics = e.Graphics;
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            using (SolidBrush accent = new SolidBrush(Mint))
            using (SolidBrush ink = new SolidBrush(Ink))
            using (StringFormat style = new StringFormat(StringFormatFlags.NoWrap))
            {
                graphics.FillEllipse(accent, body.Left, Px(18), Px(7), Px(7));
                style.Trimming = StringTrimming.EllipsisCharacter;
                graphics.DrawString(title, titleFace, accent, new Rectangle(body.Left + Px(14), Px(11), body.Width - Px(14), Px(23)), style);
                style.FormatFlags = StringFormatFlags.LineLimit;
                graphics.DrawString(text, bodyFace, ink, body, style);
            }
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                timer.Dispose();
                titleFace.Dispose();
                bodyFace.Dispose();
            }
            base.Dispose(disposing);
        }
    }

    // 对照窗只在主动选择“阅读”后打开，与后续轻译条独立，正文可选择、复制。
    private static Form Reader(Rectangle work, string caption, string translation, string source)
    {
        int width = Math.Min(work.Width - Px(32), Px(480));
        int height = Math.Min(work.Height - Px(48), Px(740));
        Form reader = new Form
        {
            Text = String.IsNullOrWhiteSpace(caption) ? "LuxTranslate" : "LuxTranslate  ·  " + caption,
            ShowIcon = false,
            KeyPreview = true,
            TopMost = true,
            StartPosition = FormStartPosition.Manual,
            MinimumSize = new Size(Px(275), Px(290)),
            Bounds = new Rectangle(work.Right - width - Px(16), work.Top + (work.Height - height) / 2, width, height),
            BackColor = Background
        };
        reader.KeyDown += delegate(object sender, KeyEventArgs e)
        {
            if (e.KeyCode == Keys.Escape) reader.Close();
        };
        SplitContainer split = new SplitContainer
        {
            Orientation = Orientation.Horizontal,
            Size = reader.ClientSize,
            Dock = DockStyle.Fill,
            BackColor = Color.FromArgb(54, 68, 85),
            SplitterWidth = Px(5),
            SplitterDistance = reader.ClientSize.Height / 2,
            Panel1MinSize = Px(90),
            Panel2MinSize = Px(90)
        };
        AddPane(split.Panel1, Local("译文", "Translation"), translation, Ink, 18);
        AddPane(split.Panel2, Local("原文", "Original"), source, Color.FromArgb(200, 211, 226), 16);
        reader.Controls.Add(split);
        return reader;
    }

    private static void AddPane(Panel pane, string label, string text, Color color, int size)
    {
        pane.BackColor = Background;
        pane.Padding = new Padding(Px(16), Px(12), Px(12), Px(14));
        pane.Controls.Add(new RichTextBox
        {
            Dock = DockStyle.Fill,
            ReadOnly = true,
            DetectUrls = false,
            BorderStyle = BorderStyle.None,
            BackColor = Background,
            ForeColor = color,
            Font = Face(size),
            ScrollBars = RichTextBoxScrollBars.Vertical,
            Text = text
        });
        pane.Controls.Add(new Label
        {
            Text = label,
            ForeColor = Mint,
            Font = Face(14),
            Dock = DockStyle.Top,
            Height = Px(31)
        });
    }
}
