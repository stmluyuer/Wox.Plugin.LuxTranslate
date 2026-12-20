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

    private static string Decode(string line)
    {
        return Encoding.UTF8.GetString(Convert.FromBase64String(line)).Replace('\0', '\uFFFD');
    }

    private static class ClipboardGuard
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
        [DllImport("kernel32.dll")]
        private static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
        [DllImport("kernel32.dll")]
        private static extern IntPtr GlobalLock(IntPtr memory);
        [DllImport("kernel32.dll")]
        private static extern bool GlobalUnlock(IntPtr memory);
        [DllImport("kernel32.dll")]
        private static extern IntPtr GlobalFree(IntPtr memory);

        public static string Run(string[] header, StreamReader input, StreamWriter output)
        {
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

                // OpenClipboard(NULL) 后清空会丢失所有者，不能可靠地 SetClipboardData。
                using (Control owner = new Control())
                {
                    IntPtr handle = owner.Handle;
                    output.WriteLine("ready");
                    if (input.ReadLine() != "commit" || !OpenClipboard(handle)) return "unavailable";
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
            }
            finally { if (memory != IntPtr.Zero) GlobalFree(memory); }
        }
    }

    [STAThread]
    private static int Main()
    {
        try
        {
            using (StreamReader input = new StreamReader(Console.OpenStandardInput(), Encoding.ASCII))
            using (StreamWriter output = new StreamWriter(Console.OpenStandardOutput(), Encoding.ASCII))
            {
                output.AutoFlush = true;
                string[] header = input.ReadLine().Split(' ');
                if (header[0] == "clipboard")
                {
                    output.WriteLine(ClipboardGuard.Run(header, input, output));
                    return 0;
                }
                bool reading = header[0] == "reader";
                int duration = int.Parse(header[1]);
                chinese = header[2] == "zh";
                bool streaming = !reading && header.Length > 8 && header[8] == "stream";
                string[] first = streaming ? input.ReadLine().Split(' ') : null;
                string caption = Decode(streaming ? first[2] : input.ReadLine()).Replace('\r', ' ').Replace('\n', ' ');
                string translation = Decode(streaming ? first[3] : input.ReadLine());
                Rectangle avoid = reading ? Rectangle.Empty :
                    new Rectangle(int.Parse(header[3]), int.Parse(header[4]), int.Parse(header[5]), int.Parse(header[6]));

                try { SetProcessDpiAwarenessContext(new IntPtr(-4)); }
                catch (EntryPointNotFoundException) { SetProcessDPIAware(); }
                Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                Point cursor = Cursor.Position;
                Screen screen = avoid.IsEmpty ? Screen.FromPoint(cursor) : Screen.FromRectangle(avoid);
                Rectangle work = screen.WorkingArea;
                scale = MonitorScale(new Point(work.Left + work.Width / 2, work.Top + work.Height / 2));
                using (Form window = reading
                    ? (Form)new Reader(work, caption, translation, input, output, int.Parse(header[3]))
                    : new Strip(work, cursor, header[0], duration, caption, translation, Rectangle.Intersect(avoid, work), header[7] == "1", first, output))
                {
                    if (streaming) window.FormClosed += delegate { output.WriteLine("closed"); };
                    window.Shown += delegate
                    {
                        if (reading)
                        {
                            window.Refresh();
                            output.WriteLine((char)1);
                        }
                        // 仅管道线程阻塞读取，窗口保持响应；父进程异常退出也能回收固定窗。
                        System.Threading.Thread watcher = new System.Threading.Thread(delegate()
                        {
                            try
                            {
                                string line;
                                while ((line = input.ReadLine()) != null)
                                {
                                    if (reading) window.BeginInvoke(new Action<string>(((Reader)window).Receive), line);
                                    else if (streaming) window.BeginInvoke(new Action<string>(((Strip)window).Receive), line);
                                }
                            }
                            catch (IOException) {}
                            catch (InvalidOperationException) {}
                            Environment.Exit(0);
                        });
                        watcher.IsBackground = true;
                        watcher.Start();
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
        private readonly StreamWriter output;
        private readonly int duration, maxWidth, maxHeight, gap;
        private readonly bool recall, growing;
        private string title, text;
        private Rectangle body;
        private int shapeHeight;

        public Strip(Rectangle work, Point cursor, string position, int duration, string caption, string translation,
            Rectangle avoid, bool recall, string[] first, StreamWriter output)
        {
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = false;
            TopMost = true;
            DoubleBuffered = true;
            BackColor = Background;
            this.output = output;
            this.duration = duration;
            this.recall = recall;
            growing = first != null && first[1] == "progress";
            gap = Px(16);
            maxWidth = Math.Min(Px(640), work.Width - 4 * gap);
            maxHeight = Math.Min(Px(185), work.Height / 3);
            LayoutText(caption, translation, first == null ? "" : first[1]);

            // 预读时按最大正文预留避让位置，只绘制当前内容。后文向下长，首句不跟着移动或重新换行。
            int w = body.Width + 2 * gap;
            int h = body.Top + (growing ? maxHeight : body.Height) + Px(14);
            int x = work.Left + (work.Width - w) / 2;
            int y = position == "top" ? work.Top + Px(28) : work.Bottom - h - Px(36);
            if (position == "cursor")
            {
                x = Math.Max(work.Left + gap, Math.Min(cursor.X - w / 2, work.Right - w - gap));
                y = cursor.Y + Px(30);
                if (y + h > work.Bottom - gap) y = Math.Max(work.Top + gap, cursor.Y - h - gap);
            }
            Rectangle preferred = new Rectangle(x, y, w, h);
            Bounds = avoid.IsEmpty ? preferred : Place(work, avoid, preferred, position == "cursor", gap);
            UpdateShape();
            if (duration > 0)
            {
                timer.Interval = duration;
                timer.Tick += delegate { Close(); };
            }
            Shown += delegate { Render(first); };
        }

        public void Receive(string line)
        {
            if (IsDisposed || Disposing) return;
            string[] frame = line.Split(' ');
            LayoutText(Decode(frame[2]).Replace('\r', ' ').Replace('\n', ' '), Decode(frame[3]), frame[1]);
            UpdateShape();
            Render(frame);
        }

        private void Render(string[] frame)
        {
            // 回执只代表窗体已重绘。预读阶段不计时，完整或中断的最后一帧才开始阅读时长。
            Refresh();
            if (frame == null) output.WriteLine((char)1);
            else output.WriteLine("shown " + frame[0] + " " + frame[1]);
            if (duration > 0 && (frame == null || frame[1] != "progress")) timer.Start();
        }

        private void LayoutText(string caption, string translation, string phase)
        {
            text = translation;
            if (translation.Length > 2048)
                text = translation.Substring(0, Char.IsHighSurrogate(translation[2047]) ? 2047 : 2048) + "…";
            using (Graphics graphics = Graphics.FromHwnd(IntPtr.Zero))
            {
                SizeF measured = graphics.MeasureString(text, bodyFace, maxWidth);
                title = String.IsNullOrWhiteSpace(caption) ? "LuxTranslate" : caption;
                if (duration == 0) title = Local("固定 · tr /hide 关闭", "Pinned · tr /hide to close") + "  ·  " + title;
                if (translation.Length > 2048 || measured.Height > maxHeight)
                    title = (recall ? Local("节选 · tr /last 回看", "Excerpt · tr /last to reopen") : Local("节选 · tr /last 看全文", "Excerpt · tr /last for full text")) + "  ·  " + title;
                if (phase == "progress") title = Local("翻译中", "Translating") + "  ·  " + title;
                else if (phase == "failed") title = Local("翻译中断", "Interrupted") + "  ·  " + title;
                else if (phase == "done") title = Local("已完成", "Complete") + "  ·  " + title;
                int titleWidth = (int)Math.Ceiling(graphics.MeasureString(title, titleFace).Width) + Px(16);
                int width = growing || measured.Height > Px(34) ? maxWidth : (int)Math.Ceiling(measured.Width) + Px(3);
                width = Math.Min(maxWidth, Math.Max(Math.Max(width, titleWidth), Px(142)));
                body = new Rectangle(gap, Px(37), width, Math.Min(maxHeight, (int)Math.Ceiling(measured.Height) + Px(2)));
            }
        }

        private void UpdateShape()
        {
            int w = body.Width + 2 * gap, h = body.Bottom + Px(14);
            if (shapeHeight == h) return;
            shapeHeight = h;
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
        }

        // 先选框选区域所在屏幕，再比较上下左右的实际重叠面积。区域过大时尽量少挡字。
        private static Rectangle Place(Rectangle work, Rectangle avoid, Rectangle preferred, bool nearby, int gap)
        {
            int w = preferred.Width, h = preferred.Height;
            int x = avoid.Left + (avoid.Width - w) / 2, y = avoid.Top + (avoid.Height - h) / 2;
            if (nearby) preferred.Location = new Point(x, avoid.Bottom + gap);
            Rectangle best = preferred;
            long score = long.MaxValue;
            foreach (Point point in new[] { preferred.Location, new Point(x, avoid.Bottom + gap),
                new Point(x, avoid.Top - gap - h), new Point(avoid.Left - gap - w, y), new Point(avoid.Right + gap, y) })
            {
                Rectangle candidate = new Rectangle(
                    Math.Max(work.Left + gap, Math.Min(point.X, work.Right - gap - w)),
                    Math.Max(work.Top + gap, Math.Min(point.Y, work.Bottom - gap - h)), w, h);
                Rectangle overlap = Rectangle.Intersect(candidate, avoid);
                long cost = (long)overlap.Width * overlap.Height * 1000000
                    + Math.Abs(candidate.Left - preferred.Left) + Math.Abs(candidate.Top - preferred.Top);
                if (cost < score) { best = candidate; score = cost; }
            }
            return best;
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

    // 每侧都用一个连续可复制的正文控件。范围由翻译任务提供，不按字数猜测另一边的句界。
    private sealed class Pane : RichTextBox
    {
        [DllImport("user32.dll")]
        private static extern IntPtr SendMessage(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam);
        private const int WM_SETREDRAW = 11, EM_GETFIRSTVISIBLELINE = 0xCE, EM_LINESCROLL = 0xB6;
        private readonly Label heading;
        private readonly string name;
        private readonly int[] start;
        private readonly int[] end;
        private int first = -1, last;

        public Pane(Panel panel, string label, string text, Color color, int size, int count)
        {
            name = label;
            start = new int[count];
            end = new int[count];
            Dock = DockStyle.Fill;
            ReadOnly = true;
            DetectUrls = false;
            BorderStyle = BorderStyle.None;
            BackColor = Background;
            ForeColor = color;
            Font = Face(size);
            ScrollBars = RichTextBoxScrollBars.Vertical;
            Text = text;
            panel.BackColor = Background;
            panel.Padding = new Padding(Px(16), Px(11), Px(12), Px(10));
            heading = new Label { Text = label, ForeColor = Mint, Font = Face(14), Dock = DockStyle.Top, Height = Px(29) };
            panel.Controls.Add(this);
            panel.Controls.Add(heading);
        }

        public void Group(int index, int offset, int length)
        {
            start[index] = offset;
            end[index] = offset + length;
        }

        public int Locate(int index)
        {
            int hit = Array.BinarySearch(start, index);
            return hit < 0 ? Math.Max(0, ~hit - 1) : hit;
        }

        public int TopLine
        {
            get { return SendMessage(Handle, EM_GETFIRSTVISIBLELINE, IntPtr.Zero, IntPtr.Zero).ToInt32(); }
            set
            {
                int delta = Math.Max(0, value) - TopLine;
                if (delta != 0) SendMessage(Handle, EM_LINESCROLL, IntPtr.Zero, new IntPtr(delta));
            }
        }

        public int LineAt(int index) { return GetLineFromCharIndex(start[index]); }

        public int LineSpan(int index)
        {
            return Math.Max(0, GetLineFromCharIndex(Math.Max(start[index], end[index] - 1)) - LineAt(index));
        }

        public int ScrollInset { get { return Math.Max(1, ClientSize.Height / Font.Height / 3); } }

        public void Mark(int from, int to)
        {
            if (first == from && last == to) return;
            int scroll = TopLine, pos = SelectionStart, length = SelectionLength;
            SendMessage(Handle, WM_SETREDRAW, IntPtr.Zero, IntPtr.Zero);
            try
            {
                if (first >= 0)
                {
                    Select(start[first], end[last] - start[first]);
                    SelectionBackColor = Background;
                }
                first = from;
                last = to;
                Select(start[first], end[last] - start[first]);
                SelectionBackColor = Color.FromArgb(42, 67, 80);
                Select(pos, length);
                TopLine = scroll;
                heading.Text = name + "     " + (first + 1) + (last == first ? "" : "–" + (last + 1)) + " / " + start.Length;
            }
            finally
            {
                SendMessage(Handle, WM_SETREDRAW, new IntPtr(1), IntPtr.Zero);
                Invalidate();
            }
        }
    }

    private sealed class Reader : Form
    {
        private readonly StreamWriter output;
        private readonly Pane original;
        private readonly Pane translated;
        private readonly RichTextBox detail;
        private readonly Button query, back;
        private readonly string provider;
        private readonly string help;
        private bool syncing, ready;
        private int version, originalTop, translatedTop;
        private string word;

        public Reader(Rectangle work, string caption, string translation, StreamReader input, StreamWriter output, int count)
        {
            this.output = output;
            string source = Decode(input.ReadLine());
            provider = Decode(input.ReadLine());
            int width = Math.Min(work.Width - Px(32), Px(535));
            int height = Math.Min(work.Height - Px(48), Px(824));
            Text = String.IsNullOrWhiteSpace(caption) ? "LuxTranslate" : "LuxTranslate  ·  " + caption;
            ShowIcon = false;
            KeyPreview = true;
            TopMost = true;
            StartPosition = FormStartPosition.Manual;
            MinimumSize = new Size(Px(355), Px(450));
            Bounds = new Rectangle(work.Right - width - Px(16), work.Top + (work.Height - height) / 2, width, height);
            BackColor = Background;

            SplitContainer split = new SplitContainer
            {
                Orientation = Orientation.Horizontal,
                Size = ClientSize,
                Dock = DockStyle.Fill,
                BackColor = Color.FromArgb(54, 68, 85),
                SplitterWidth = Px(5),
                Panel1MinSize = Px(90),
                Panel2MinSize = Px(90)
            };
            translated = new Pane(split.Panel1, Local("译文", "Translation"), translation, Ink, 18, count);
            original = new Pane(split.Panel2, Local("原文", "Original"), source, Color.FromArgb(213, 223, 235), 16, count);
            for (int i = 0; i < count; i++)
            {
                string[] range = input.ReadLine().Split(' ');
                original.Group(i, int.Parse(range[0]), int.Parse(range[1]));
                translated.Group(i, int.Parse(range[2]), int.Parse(range[3]));
            }

            // 预留查词区：选择、查询、返回均不改变正文高度，不把长文送回顶部。
            Panel footer = new Panel
            {
                Dock = DockStyle.Bottom, Height = Px(provider == "" ? 60 : 152),
                BackColor = Color.FromArgb(31, 42, 58), Padding = new Padding(Px(15), Px(10), Px(15), Px(10))
            };
            help = provider == "" ? Local("本地对照 · 点任一侧定位对应段落", "Local view · Click either pane to match passages")
                : Local("点原文中的词，或拖选短语。确认词和原句后再发送。", "Click a word or select a phrase in the original. Review the sentence before sending.");
            detail = new RichTextBox
            {
                Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, DetectUrls = false, ReadOnly = true,
                Font = Face(15), ForeColor = Ink, BackColor = footer.BackColor, ScrollBars = RichTextBoxScrollBars.Vertical, Text = help
            };
            Panel actions = new Panel { Dock = DockStyle.Bottom, Height = Px(36), Visible = provider != "" };
            query = ActionButton(provider + Local(" · 发送所选词和本句查词", " · Send word & sentence"), DockStyle.Fill);
            back = ActionButton(Local("返回 · Esc", "Back · Esc"), DockStyle.Right);
            query.Click += delegate
            {
                query.Enabled = false;
                detail.Text = word + Local("  ·  查询中…", "  ·  Looking up…");
                output.WriteLine("query " + version);
            };
            back.Click += delegate { ReturnToReading(); };
            actions.Controls.Add(query);
            actions.Controls.Add(back);
            footer.Controls.Add(detail);
            footer.Controls.Add(actions);
            Controls.Add(split);
            Controls.Add(footer);
            split.SplitterDistance = (ClientSize.Height - footer.Height) / 2;
            Shown += delegate
            {
                original.Mark(0, 0);
                translated.Mark(0, 0);
                ready = true;
            };
            Bind(translated, original);
            Bind(original, translated);
        }

        private static Button ActionButton(string text, DockStyle dock)
        {
            Button button = new Button
            {
                Text = text, UseMnemonic = false, AutoEllipsis = true, Dock = dock, Width = Px(108),
                ForeColor = dock == DockStyle.Fill ? Mint : Ink, BackColor = Color.FromArgb(43, 62, 80),
                Font = Face(13), FlatStyle = FlatStyle.Flat, Enabled = false
            };
            button.FlatAppearance.BorderSize = 0;
            return button;
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (keyData != Keys.Escape) return base.ProcessCmdKey(ref msg, keyData);
            if (back.Enabled) ReturnToReading();
            else Close();
            return true;
        }

        private void Bind(Pane here, Pane other)
        {
            here.MouseUp += delegate(object sender, MouseEventArgs e)
            {
                if (e.Button != MouseButtons.Left) return;
                int index = here.SelectionLength > 0 ? here.SelectionStart : here.GetCharIndexFromPosition(e.Location);
                FocusRange(here, other, index, true);
            };
            here.KeyUp += delegate(object sender, KeyEventArgs e)
            {
                if ((int)e.KeyCode >= (int)Keys.PageUp && (int)e.KeyCode <= (int)Keys.Down)
                    FocusRange(here, other, here.SelectionStart, false);
            };
            here.VScroll += delegate
            {
                if (!ready || syncing) return;
                syncing = true;
                try
                {
                    int anchor = here.GetCharIndexFromPosition(new Point(1, here.ClientSize.Height / 3));
                    int index = here.Locate(anchor);
                    int span = here.LineSpan(index);
                    double progress = span == 0 ? 0 : (double)(here.GetLineFromCharIndex(anchor) - here.LineAt(index)) / span;
                    here.Mark(index, index);
                    other.Mark(index, index);
                    other.TopLine = other.LineAt(index) + (int)Math.Round(progress * other.LineSpan(index)) - other.ScrollInset;
                }
                finally { syncing = false; }
            };
        }

        private void FocusRange(Pane here, Pane other, int index, bool click)
        {
            if (!ready || syncing) return;
            syncing = true;
            try
            {
                int length = here.SelectionLength;
                int first = here.Locate(index), last = here.Locate(index + Math.Max(0, length - 1));
                here.Mark(first, last);
                other.Mark(first, last);
                other.TopLine = other.LineAt(first) - other.ScrollInset;
                if (provider == "") return;
                ResetChoice();
                if (here != original || first != last || (!click && length == 0)) return;
                originalTop = original.TopLine;
                translatedTop = translated.TopLine;
                back.Enabled = true;
                output.WriteLine("pick " + version + " " + first + " " + index + " " + length);
            }
            finally { syncing = false; }
        }

        private void ResetChoice()
        {
            version++;
            if (back.Enabled) output.WriteLine("reset");
            back.Enabled = query.Enabled = false;
            detail.Text = help;
        }

        private void ReturnToReading()
        {
            syncing = true;
            try
            {
                ResetChoice();
                original.Focus();
                original.Select(original.SelectionStart, 0);
                int index = original.Locate(original.SelectionStart);
                original.Mark(index, index);
                translated.Mark(index, index);
                original.TopLine = originalTop;
                translated.TopLine = translatedTop;
            }
            finally { syncing = false; }
        }

        public void Receive(string line)
        {
            string[] fields = line.Split(' ');
            if (int.Parse(fields[1]) != version || !back.Enabled) return;
            switch (fields[0])
            {
                case "pick":
                    int offset = int.Parse(fields[2]), length = int.Parse(fields[3]), start = int.Parse(fields[4]);
                    string sentence = Decode(fields[5]);
                    word = sentence.Substring(start, length);
                    syncing = true;
                    try
                    {
                        original.Select(offset, length);
                        original.TopLine = originalTop;
                    }
                    finally { syncing = false; }
                    detail.Text = word + "   ·   " + sentence;
                    detail.Select(detail.TextLength - sentence.Length + start, length);
                    detail.SelectionColor = Mint;
                    detail.SelectionBackColor = Color.FromArgb(45, 80, 87);
                    detail.ScrollToCaret();
                    detail.Select(detail.SelectionStart, 0);
                    query.Enabled = true;
                    break;
                case "skip":
                    detail.Text = Local("仅本地对照 · 请在非代码原句中选词或短语。", "Local match only · Choose a word or short phrase within a non-code sentence.");
                    break;
                case "answer":
                    detail.Text = word + "   ·   " + provider + "\n" + Decode(fields[2]);
                    break;
                case "error":
                    detail.Text = word + Local("   ·   查询失败，保留原译。可重新选择后再试。", "   ·   Lookup failed. Original translation kept. Select again to retry.");
                    break;
            }
        }
    }
}
