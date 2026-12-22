using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace MonitorToggle
{
    public static class Theme
    {
        // Vorssaint / Linear dark palette
        public static readonly Color WindowBg      = Color.FromArgb(14, 16, 22);
        public static readonly Color SidebarBg     = Color.FromArgb(20, 23, 32);
        public static readonly Color CardBg        = Color.FromArgb(24, 28, 39);
        public static readonly Color CardHover     = Color.FromArgb(31, 36, 50);
        public static readonly Color InputBg       = Color.FromArgb(17, 20, 28);
        public static readonly Color Border        = Color.FromArgb(40, 47, 64);
        public static readonly Color BorderStrong  = Color.FromArgb(56, 65, 89);

        public static readonly Color Accent        = Color.FromArgb(99, 102, 241);
        public static readonly Color AccentHover   = Color.FromArgb(118, 121, 248);
        public static readonly Color AccentSoft    = Color.FromArgb(34, 38, 64);
        public static readonly Color Cyan          = Color.FromArgb(56, 189, 248);

        public static readonly Color TextPrimary   = Color.FromArgb(241, 245, 249);
        public static readonly Color TextSecondary = Color.FromArgb(148, 163, 184);
        public static readonly Color TextMuted     = Color.FromArgb(100, 116, 139);

        public static readonly Color Green         = Color.FromArgb(52, 211, 153);
        public static readonly Color GreenSoft     = Color.FromArgb(17, 46, 39);
        public static readonly Color Amber         = Color.FromArgb(251, 191, 36);
        public static readonly Color AmberSoft     = Color.FromArgb(50, 38, 16);
        public static readonly Color Red           = Color.FromArgb(248, 113, 113);
        public static readonly Color RedSoft       = Color.FromArgb(56, 24, 29);

        public static readonly Font FontBrand      = new Font("Segoe UI Semibold", 13f, FontStyle.Regular);
        public static readonly Font FontTitle      = new Font("Segoe UI Semibold", 16f, FontStyle.Regular);
        public static readonly Font FontCardTitle  = new Font("Segoe UI Semibold", 10f, FontStyle.Regular);
        public static readonly Font FontBody       = new Font("Segoe UI", 9.2f, FontStyle.Regular);
        public static readonly Font FontBodyBold   = new Font("Segoe UI Semibold", 9.2f, FontStyle.Regular);
        public static readonly Font FontSmall      = new Font("Segoe UI", 8.3f, FontStyle.Regular);
        public static readonly Font FontPill       = new Font("Segoe UI Semibold", 8f, FontStyle.Regular);
        public static readonly Font FontMono       = new Font("Consolas", 9.2f, FontStyle.Regular);

        [DllImport("dwmapi.dll")]
        private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);

        [DllImport("uxtheme.dll", CharSet = CharSet.Unicode)]
        public static extern int SetWindowTheme(IntPtr hwnd, string pszSubAppName, string pszSubIdList);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr SendMessage(IntPtr hWnd, int msg, IntPtr wParam, string lParam);

        public static void ApplyDarkScrollbars(Control c)
        {
            if (c == null || !c.IsHandleCreated) return;
            try { SetWindowTheme(c.Handle, "DarkMode_Explorer", null); } catch { }
        }

        public static void SetPlaceholder(TextBox tb, string text)
        {
            if (tb == null || !tb.IsHandleCreated) return;
            try { SendMessage(tb.Handle, 0x1501, new IntPtr(1), text); } catch { }
        }

        public static void ApplyDarkTitleBar(Form form)
        {
            if (form == null || !form.IsHandleCreated) return;
            try
            {
                int dark = 1;
                DwmSetWindowAttribute(form.Handle, 20, ref dark, sizeof(int));
                DwmSetWindowAttribute(form.Handle, 19, ref dark, sizeof(int));
                int corner = 2; // DWMWCP_ROUND
                DwmSetWindowAttribute(form.Handle, 33, ref corner, sizeof(int));
            }
            catch { }
        }

        public static GraphicsPath RoundRect(RectangleF r, float radius)
        {
            GraphicsPath p = new GraphicsPath();
            float d = radius * 2f;
            if (d > r.Width) d = r.Width;
            if (d > r.Height) d = r.Height;
            p.AddArc(r.X, r.Y, d, d, 180, 90);
            p.AddArc(r.Right - d, r.Y, d, d, 270, 90);
            p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
            p.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
            p.CloseFigure();
            return p;
        }

        public static Icon CreateKeystoneIcon(int size, bool amber)
        {
            using (Bitmap bmp = DrawLogoBitmap(size, amber))
            {
                IntPtr h = bmp.GetHicon();
                try { return (Icon)Icon.FromHandle(h).Clone(); }
                finally { DestroyIcon(h); }
            }
        }

        [DllImport("user32.dll")]
        private static extern bool DestroyIcon(IntPtr handle);

        public static Bitmap DrawLogoBitmap(int size, bool amber)
        {
            Bitmap bmp = new Bitmap(size, size, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
            using (Graphics g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.HighQuality;
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.Clear(Color.Transparent);

                float s = size;
                float pad = s * 0.05f;
                float w = s - pad * 2f;
                RectangleF bgRect = new RectangleF(pad, pad, w, w);
                using (GraphicsPath bgPath = RoundRect(bgRect, s * 0.24f))
                {
                    using (LinearGradientBrush bg = new LinearGradientBrush(bgRect, Color.FromArgb(255, 24, 27, 44), Color.FromArgb(255, 11, 13, 20), LinearGradientMode.ForwardDiagonal))
                        g.FillPath(bg, bgPath);
                    using (LinearGradientBrush glow = new LinearGradientBrush(bgRect, Color.FromArgb(75, 99, 102, 241), Color.FromArgb(0, 56, 189, 248), LinearGradientMode.ForwardDiagonal))
                        g.FillPath(glow, bgPath);
                    using (Pen pen = new Pen(Color.FromArgb(95, 148, 163, 255), Math.Max(1f, s * 0.02f)))
                        g.DrawPath(pen, bgPath);
                }

                PointF[] ksPts = new PointF[]
                {
                    new PointF(s * 0.22f, s * 0.23f),
                    new PointF(s * 0.78f, s * 0.23f),
                    new PointF(s * 0.655f, s * 0.63f),
                    new PointF(s * 0.345f, s * 0.63f)
                };
                using (GraphicsPath ksPath = RoundedPoly(ksPts, s * 0.065f))
                {
                    Color c1 = amber ? Amber : Color.FromArgb(255, 129, 140, 248);
                    Color c2 = amber ? Color.FromArgb(255, 245, 158, 11) : Cyan;
                    using (LinearGradientBrush b = new LinearGradientBrush(new RectangleF(s * 0.2f, s * 0.22f, s * 0.6f, s * 0.43f), c1, c2, LinearGradientMode.ForwardDiagonal))
                        g.FillPath(b, ksPath);
                }

                PointF[] cutPts = new PointF[]
                {
                    new PointF(s * 0.50f, s * 0.33f),
                    new PointF(s * 0.59f, s * 0.43f),
                    new PointF(s * 0.50f, s * 0.53f),
                    new PointF(s * 0.41f, s * 0.43f)
                };
                using (GraphicsPath cutPath = RoundedPoly(cutPts, s * 0.025f))
                using (SolidBrush b = new SolidBrush(Color.FromArgb(255, 15, 17, 28)))
                    g.FillPath(b, cutPath);

                RectangleF barRect = new RectangleF(s * 0.31f, s * 0.705f, s * 0.38f, s * 0.085f);
                using (GraphicsPath barPath = RoundRect(barRect, barRect.Height * 0.5f))
                {
                    Color b1 = amber ? Color.FromArgb(255, 245, 158, 11) : Cyan;
                    Color b2 = amber ? Amber : Color.FromArgb(255, 129, 140, 248);
                    using (LinearGradientBrush b = new LinearGradientBrush(barRect, b1, b2, LinearGradientMode.Horizontal))
                        g.FillPath(b, barPath);
                }
            }
            return bmp;
        }

        private static GraphicsPath RoundedPoly(PointF[] pts, float radius)
        {
            GraphicsPath p = new GraphicsPath();
            int n = pts.Length;
            for (int i = 0; i < n; i++)
            {
                PointF prev = pts[(i - 1 + n) % n];
                PointF curr = pts[i];
                PointF next = pts[(i + 1) % n];
                float dx1 = prev.X - curr.X, dy1 = prev.Y - curr.Y;
                float dx2 = next.X - curr.X, dy2 = next.Y - curr.Y;
                float l1 = (float)Math.Sqrt(dx1 * dx1 + dy1 * dy1);
                float l2 = (float)Math.Sqrt(dx2 * dx2 + dy2 * dy2);
                float r = Math.Min(radius, Math.Min(l1, l2) * 0.35f);
                PointF p1 = new PointF(curr.X + dx1 / l1 * r, curr.Y + dy1 / l1 * r);
                PointF p2 = new PointF(curr.X + dx2 / l2 * r, curr.Y + dy2 / l2 * r);
                PointF c1 = new PointF(p1.X + (curr.X - p1.X) * 0.66f, p1.Y + (curr.Y - p1.Y) * 0.66f);
                PointF c2 = new PointF(p2.X + (curr.X - p2.X) * 0.66f, p2.Y + (curr.Y - p2.Y) * 0.66f);
                p.AddBezier(p1, c1, c2, p2);
            }
            p.CloseFigure();
            return p;
        }

        public static Panel CreateCard(Padding pad)
        {
            RoundedCardPanel p = new RoundedCardPanel();
            p.BackColor = Color.Transparent;
            p.Padding = pad;
            p.Margin = new Padding(0, 0, 0, 14);
            return p;
        }

        public static Button CreateButton(string text, bool primary, bool danger = false)
        {
            Button b = new Button();
            b.Text = text;
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderSize = primary ? 0 : 1;
            b.FlatAppearance.BorderColor = danger ? Color.FromArgb(110, 45, 52) : BorderStrong;
            b.BackColor = primary ? Accent : (danger ? RedSoft : CardHover);
            b.ForeColor = primary ? Color.White : (danger ? Red : TextPrimary);
            b.FlatAppearance.MouseOverBackColor = primary ? AccentHover : (danger ? Color.FromArgb(88, 32, 38) : Color.FromArgb(42, 49, 68));
            b.FlatAppearance.MouseDownBackColor = primary ? Color.FromArgb(80, 84, 210) : BorderStrong;
            b.EnabledChanged += delegate
            {
                if (b.Enabled)
                {
                    b.ForeColor = primary ? Color.White : (danger ? Red : TextPrimary);
                    b.BackColor = primary ? Accent : (danger ? RedSoft : CardHover);
                }
                else
                {
                    b.ForeColor = TextMuted;
                    b.BackColor = InputBg;
                }
            };
            b.Font = primary ? FontBodyBold : FontBody;
            b.Cursor = Cursors.Hand;
            b.Height = 32;
            b.Padding = new Padding(12, 0, 12, 0);
            b.AutoSize = true;
            b.AutoSizeMode = AutoSizeMode.GrowAndShrink;
            return b;
        }

        public static Label CreateLabel(string text, Font font, Color color)
        {
            Label l = new Label();
            l.Text = text;
            l.Font = font;
            l.ForeColor = color;
            l.AutoSize = true;
            l.BackColor = Color.Transparent;
            return l;
        }

        public static CheckBox CreateCheck(string text, bool isBold = false)
        {
            CheckBox c = new CheckBox();
            c.Text = text;
            c.Font = isBold ? FontBodyBold : FontBody;
            c.ForeColor = TextPrimary;
            c.BackColor = Color.Transparent;
            c.AutoSize = true;
            c.Cursor = Cursors.Hand;
            return c;
        }

        public static ToolStripProfessionalRenderer CreateDarkMenuRenderer()
        {
            return new ToolStripProfessionalRenderer(new DarkMenuColorTable());
        }
    }

    public class RoundedCardPanel : Panel
    {
        public Color FillColor { get; set; }
        public Color StrokeColor { get; set; }
        public float CornerRadius { get; set; }

        public RoundedCardPanel()
        {
            FillColor = Theme.CardBg;
            StrokeColor = Theme.Border;
            CornerRadius = 10f;
            DoubleBuffered = true;
            ResizeRedraw = true;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            RectangleF rect = new RectangleF(0.5f, 0.5f, Width - 2f, Height - 2f);
            if (rect.Width <= 2 || rect.Height <= 2) return;
            using (GraphicsPath path = Theme.RoundRect(rect, CornerRadius))
            using (SolidBrush fill = new SolidBrush(FillColor))
            using (Pen stroke = new Pen(StrokeColor, 1f))
            {
                e.Graphics.FillPath(fill, path);
                e.Graphics.DrawPath(stroke, path);
            }
        }
    }

    public class PillBadge : Label
    {
        public Color FillColor { get; set; }
        public Color StrokeColor { get; set; }

        public PillBadge()
        {
            FillColor = Theme.AccentSoft;
            StrokeColor = Color.Transparent;
            ForeColor = Theme.TextPrimary;
            Font = Theme.FontPill;
            TextAlign = ContentAlignment.MiddleCenter;
            AutoSize = false;
            Height = 24;
            DoubleBuffered = true;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            e.Graphics.Clear(Parent != null ? Parent.BackColor : Theme.CardBg);
            RectangleF r = new RectangleF(0.5f, 0.5f, Width - 2f, Height - 2f);
            using (GraphicsPath p = Theme.RoundRect(r, r.Height * 0.5f))
            using (SolidBrush fill = new SolidBrush(FillColor))
            {
                e.Graphics.FillPath(fill, p);
                if (StrokeColor.A > 0)
                {
                    using (Pen pen = new Pen(StrokeColor, 1f))
                        e.Graphics.DrawPath(pen, p);
                }
            }
            TextRenderer.DrawText(e.Graphics, Text, Font, ClientRectangle, ForeColor,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis);
        }
    }

    public class SidebarNavButton : Control
    {
        private bool _active;
        private bool _hover;

        public bool Active
        {
            get { return _active; }
            set { _active = value; Invalidate(); }
        }

        public string Glyph { get; set; }

        public SidebarNavButton()
        {
            Glyph = "\u2022";
            Height = 38;
            Cursor = Cursors.Hand;
            Font = Theme.FontBodyBold;
            ForeColor = Theme.TextSecondary;
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint, true);
        }

        protected override void OnMouseEnter(EventArgs e) { _hover = true; Invalidate(); base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { _hover = false; Invalidate(); base.OnMouseLeave(e); }

        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            e.Graphics.Clear(Theme.SidebarBg);

            if (_active || _hover)
            {
                RectangleF r = new RectangleF(8, 2, Width - 16, Height - 4);
                using (GraphicsPath p = Theme.RoundRect(r, 8f))
                using (SolidBrush b = new SolidBrush(_active ? Theme.AccentSoft : Color.FromArgb(28, 32, 46)))
                    e.Graphics.FillPath(b, p);
            }

            if (_active)
            {
                RectangleF bar = new RectangleF(8, 10, 3.5f, Height - 20);
                using (GraphicsPath bp = Theme.RoundRect(bar, 2f))
                using (SolidBrush bb = new SolidBrush(Theme.Accent))
                    e.Graphics.FillPath(bb, bp);
            }

            Color fg = _active ? Theme.TextPrimary : (_hover ? Theme.TextPrimary : Theme.TextSecondary);
            Color gCol = _active ? Theme.Cyan : fg;
            Rectangle gRect = new Rectangle(22, 0, 24, Height);
            Rectangle tRect = new Rectangle(48, 0, Width - 58, Height);
            TextRenderer.DrawText(e.Graphics, Glyph, new Font("Segoe UI Symbol", 11f), gRect, gCol, TextFormatFlags.VerticalCenter | TextFormatFlags.HorizontalCenter);
            TextRenderer.DrawText(e.Graphics, Text, _active ? Theme.FontBodyBold : Theme.FontBody, tRect, fg, TextFormatFlags.VerticalCenter | TextFormatFlags.Left);
        }
    }

    public class DarkMenuColorTable : ProfessionalColorTable
    {
        public override Color MenuBorder { get { return Theme.BorderStrong; } }
        public override Color MenuItemBorder { get { return Theme.AccentSoft; } }
        public override Color MenuItemSelected { get { return Theme.AccentSoft; } }
        public override Color MenuStripGradientBegin { get { return Theme.CardBg; } }
        public override Color MenuStripGradientEnd { get { return Theme.CardBg; } }
        public override Color ToolStripDropDownBackground { get { return Theme.CardBg; } }
        public override Color ImageMarginGradientBegin { get { return Theme.CardBg; } }
        public override Color ImageMarginGradientMiddle { get { return Theme.CardBg; } }
        public override Color ImageMarginGradientEnd { get { return Theme.CardBg; } }
        public override Color SeparatorDark { get { return Theme.Border; } }
        public override Color SeparatorLight { get { return Theme.Border; } }
        public override Color CheckBackground { get { return Theme.AccentSoft; } }
        public override Color CheckSelectedBackground { get { return Theme.Accent; } }
        public override Color CheckPressedBackground { get { return Theme.Accent; } }
    }
}
