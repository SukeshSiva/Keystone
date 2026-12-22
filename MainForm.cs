using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace MonitorToggle
{
    public class MainForm : Form
    {
        private const int HOTKEY_CYCLE_ID = 0x5101;
        private const int HOTKEY_QUICK_TOGGLE_ID = 0x5102;
        private const int HOTKEY_PRESET_BASE_ID = 0x5200;
        private const int HOTKEY_APP_BASE_ID = 0x5400;
        private const int WM_HOTKEY = 0x0312;
        private const int WM_DISPLAYCHANGE = 0x007E;
        private const uint MOD_NOREPEAT = 0x4000;
        private const int SW_RESTORE = 9;

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

        [DllImport("user32.dll")]
        private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);

        [DllImport("kernel32.dll")]
        private static extern uint GetCurrentThreadId();

        private enum RecordTarget { None, Cycle, QuickToggle }
        private enum PageId { HyperKey, Displays, Apps, Settings }

        private class StartupPresetItem
        {
            public string Id;
            public string Label;
            public StartupPresetItem(string id, string label) { Id = id; Label = label; }
            public override string ToString() { return Label; }
        }

        private class TapActionItem
        {
            public string Value;
            public string Label;
            public TapActionItem(string value, string label) { Value = value; Label = label; }
            public override string ToString() { return Label; }
        }

        private readonly AppConfig _config;
        private readonly bool _startMinimized;
        private readonly uint _showSettingsMessage;
        private readonly uint _hyperToggleMessage;
        private readonly uint _awakeToggleMessage;
        private HyperKeyEngine _hyperEngine;
        private KeepAwakeEngine _awakeEngine;

        private NotifyIcon _trayIcon;
        private ContextMenuStrip _trayMenu;
        private Icon _iconActive;
        private Icon _iconPaused;

        // Navigation & pages
        private SidebarNavButton _navHyper;
        private SidebarNavButton _navDisplays;
        private SidebarNavButton _navApps;
        private SidebarNavButton _navSettings;
        private PillBadge _sideHyperPill;
        private PillBadge _sideAwakePill;
        private Panel _pageHost;
        private Panel _pageHyper;
        private Panel _pageDisplays;
        private Panel _pageApps;
        private Panel _pageSettings;
        private PageId _activePage = PageId.HyperKey;

        // Apps Launcher controls
        private ListView _appList;
        private Button _btnAppLaunch;
        private Button _btnAppEdit;
        private Button _btnAppDelete;
        private readonly Dictionary<int, string> _hotkeyIdToAppId = new Dictionary<int, string>();

        // Hyper Key controls
        private CheckBox _chkHyperEnabled;
        private CheckBox _chkHyperFullscreen;
        private CheckBox _chkModCtrl;
        private CheckBox _chkModAlt;
        private CheckBox _chkModShift;
        private CheckBox _chkModWin;
        private PillBadge _pillChordPreview;
        private PillBadge _pillHyperStatus;
        private ComboBox _cmbTapAction;
        private NumericUpDown _numHyperTimeout;
        private TextBox _txtManualExe;
        private ListBox _lstHyperExclusions;
        private Button _btnHyperRemove;
        private ContextMenuStrip _commonGamesMenu;

        // Presets controls
        private ListView _presetList;
        private Button _btnApplyPreset;
        private Button _btnEditPreset;
        private Button _btnDeletePreset;
        private Label _lblCycleHotkeyValue;
        private Button _btnSetCycleHotkey;

        // Displays controls
        private ListView _monitorList;
        private Button _btnToggleSelected;
        private Button _btnTurnOn;
        private Button _btnTurnOff;
        private Button _btnRename;
        private Button _btnForget;
        private Label _lblQuickHotkeyValue;
        private Button _btnSetQuickHotkey;

        // Settings controls
        private CheckBox _chkStartWithWindows;
        private ComboBox _cmbStartupPreset;
        private CheckBox _chkNotifications;
        private CheckBox _chkAwakeScreenOn;
        private PillBadge _pillAwakeStatus;
        private Button _btnAwakeOff;
        private Button _btnAwakeAlways;
        private Button _btnAwake30;
        private Button _btnAwake60;
        private Button _btnAwake120;
        private Button _btnAwake240;

        // Status bar
        private Label _lblStatus;

        private RecordTarget _recordTarget = RecordTarget.None;
        private readonly List<int> _registeredHotkeyIds = new List<int>();
        private readonly Dictionary<int, string> _hotkeyIdToPresetId = new Dictionary<int, string>();
        private bool _suppressChecks;
        private bool _suppressStartupCombo;
        private bool _suppressHyperUi;
        private bool _allowClose;
        private bool _didStartupAction;

        private Timer _displayRefreshTimer;
        private Timer _startupActionTimer;
        private Timer _liveStatusTimer;
        private List<MonitorInfo> _currentMonitors = new List<MonitorInfo>();
        private float _dpi = 1f;

        private int S(int px) { return (int)Math.Round(px * _dpi); }
        private Padding P(int l, int t, int r, int b) { return new Padding(S(l), S(t), S(r), S(b)); }

        public MainForm(AppConfig config, bool startMinimized, uint showSettingsMessage, uint hyperToggleMessage, uint awakeToggleMessage)
        {
            _config = config;
            _startMinimized = startMinimized;
            _showSettingsMessage = showSettingsMessage;
            _hyperToggleMessage = hyperToggleMessage;
            _awakeToggleMessage = awakeToggleMessage;
            _hyperEngine = new HyperKeyEngine(_config);
            _awakeEngine = new KeepAwakeEngine(_config);

            InitializeIcons();
            InitializeUi();
            InitializeTray();

            _displayRefreshTimer = new Timer { Interval = 450 };
            _displayRefreshTimer.Tick += delegate { _displayRefreshTimer.Stop(); RefreshMonitors(true); };

            _startupActionTimer = new Timer { Interval = 2200 };
            _startupActionTimer.Tick += delegate { _startupActionTimer.Stop(); RunStartupActionIfConfigured(); };

            // Gentle status refresh (updates Hyper status when visible, and checks Keep Awake timer expiry)
            _liveStatusTimer = new Timer { Interval = 1200 };
            _liveStatusTimer.Tick += delegate
            {
                if (_awakeEngine != null && _awakeEngine.CheckExpiry())
                {
                    UpdateAwakeUi();
                    RebuildTrayMenu();
                    UpdateStatus("Keep Awake timer finished — normal sleep restored.");
                    if (_config.ShowNotifications) ShowBalloon(ToolTipIcon.Info, "Keystone", "Keep Awake timer ended.");
                }
                else if (_awakeEngine != null && _awakeEngine.Mode == KeepAwakeMode.Timed && Visible && WindowState != FormWindowState.Minimized)
                {
                    UpdateAwakeUi();
                }

                if (Visible && WindowState != FormWindowState.Minimized)
                {
                    UpdateHyperStatusUi();
                }
            };

            Load += MainForm_Load;
            FormClosing += MainForm_FormClosing;
            ResizeEnd += MainForm_ResizeEnd;
            KeyUp += MainForm_KeyUp;
            Deactivate += delegate { if (_recordTarget != RecordTarget.None) StopRecording(false); };
        }

        private void InitializeIcons()
        {
            _iconActive = Theme.CreateKeystoneIcon(32, false);
            _iconPaused = Theme.CreateKeystoneIcon(32, true);
        }

        private void InitializeUi()
        {
            using (Graphics g = CreateGraphics()) { _dpi = Math.Max(1f, g.DpiX / 96f); }

            Text = "Keystone";
            Icon = Theme.CreateKeystoneIcon(64, false);
            Font = Theme.FontBody;
            BackColor = Theme.WindowBg;
            ForeColor = Theme.TextPrimary;
            FormBorderStyle = FormBorderStyle.Sizable;
            MaximizeBox = true;
            MinimizeBox = true;
            StartPosition = FormStartPosition.CenterScreen;
            AutoScaleMode = AutoScaleMode.None;
            MinimumSize = new Size(S(880), S(620));
            int defW = Math.Max(S(1000), _config.WindowWidth);
            int defH = Math.Max(S(720), _config.WindowHeight);
            Size = new Size(defW, defH);
            KeyPreview = true;
            DoubleBuffered = true;

            // Root split: Sidebar | Content
            TableLayoutPanel shell = new TableLayoutPanel();
            shell.Dock = DockStyle.Fill;
            shell.ColumnCount = 2;
            shell.RowCount = 1;
            shell.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, S(224)));
            shell.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            shell.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            shell.Margin = Padding.Empty;
            shell.Padding = Padding.Empty;
            Controls.Add(shell);

            shell.Controls.Add(BuildSidebar(), 0, 0);

            // Right area: PageHost + slim status bar
            TableLayoutPanel right = new TableLayoutPanel();
            right.Dock = DockStyle.Fill;
            right.ColumnCount = 1;
            right.RowCount = 2;
            right.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            right.RowStyles.Add(new RowStyle(SizeType.Absolute, S(34)));
            right.Margin = Padding.Empty;
            right.Padding = Padding.Empty;
            right.BackColor = Theme.WindowBg;
            shell.Controls.Add(right, 1, 0);

            _pageHost = new Panel();
            _pageHost.Dock = DockStyle.Fill;
            _pageHost.BackColor = Theme.WindowBg;
            _pageHost.Padding = new Padding(0);
            right.Controls.Add(_pageHost, 0, 0);

            _pageHyper = BuildHyperKeyPage();
            _pageDisplays = BuildDisplaysPage();
            _pageApps = BuildAppsPage();
            _pageSettings = BuildSettingsPage();

            _pageHost.Controls.Add(_pageHyper);
            _pageHost.Controls.Add(_pageDisplays);
            _pageHost.Controls.Add(_pageApps);
            _pageHost.Controls.Add(_pageSettings);

            Panel statusBar = new Panel();
            statusBar.Dock = DockStyle.Fill;
            statusBar.BackColor = Theme.SidebarBg;
            statusBar.Paint += delegate(object s, PaintEventArgs e)
            {
                using (Pen p = new Pen(Theme.Border))
                    e.Graphics.DrawLine(p, 0, 0, statusBar.Width, 0);
            };
            _lblStatus = new Label();
            _lblStatus.Dock = DockStyle.Fill;
            _lblStatus.Padding = new Padding(20, 0, 16, 0);
            _lblStatus.TextAlign = ContentAlignment.MiddleLeft;
            _lblStatus.Font = Theme.FontSmall;
            _lblStatus.ForeColor = Theme.TextSecondary;
            _lblStatus.AutoEllipsis = true;
            statusBar.Controls.Add(_lblStatus);
            right.Controls.Add(statusBar, 0, 1);

            SwitchPage(PageId.HyperKey);
        }

        private Panel BuildSidebar()
        {
            Panel side = new Panel();
            side.Dock = DockStyle.Fill;
            side.BackColor = Theme.SidebarBg;
            side.Margin = Padding.Empty;
            side.Paint += delegate(object s, PaintEventArgs e)
            {
                using (Pen p = new Pen(Theme.Border))
                    e.Graphics.DrawLine(p, side.Width - 1, 0, side.Width - 1, side.Height);
            };

            // Brand header (DPI-safe flow layout, zero overlap)
            TableLayoutPanel brand = new TableLayoutPanel();
            brand.Dock = DockStyle.Top;
            brand.Height = S(84);
            brand.Padding = P(18, 18, 12, 12);
            brand.ColumnCount = 2;
            brand.RowCount = 1;
            brand.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, S(48)));
            brand.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));

            PictureBox logo = new PictureBox();
            logo.Image = Theme.DrawLogoBitmap(64, false);
            logo.Size = new Size(S(40), S(40));
            logo.SizeMode = PictureBoxSizeMode.Zoom;
            logo.Anchor = AnchorStyles.Left;
            logo.Margin = Padding.Empty;
            brand.Controls.Add(logo, 0, 0);

            FlowLayoutPanel brandText = new FlowLayoutPanel();
            brandText.FlowDirection = FlowDirection.TopDown;
            brandText.WrapContents = false;
            brandText.AutoSize = true;
            brandText.Anchor = AnchorStyles.Left;
            brandText.Margin = P(4, 0, 0, 0);

            Label lblBrand = Theme.CreateLabel("Keystone", Theme.FontBrand, Theme.TextPrimary);
            lblBrand.Margin = new Padding(0);
            Label lblVer = Theme.CreateLabel("DESKTOP HUB  \u00B7  v2.0", new Font("Segoe UI Semibold", 6.8f), Theme.TextMuted);
            lblVer.Margin = P(1, 2, 0, 0);
            brandText.Controls.Add(lblBrand);
            brandText.Controls.Add(lblVer);
            brand.Controls.Add(brandText, 1, 0);

            // Nav container
            Panel navWrap = new Panel();
            navWrap.Dock = DockStyle.Fill;
            navWrap.Padding = P(0, 6, 0, 0);

            _navHyper = CreateNavButton("Hyper Key", "\u2328", PageId.HyperKey, S(0));
            _navDisplays = CreateNavButton("Displays", "\u25A3", PageId.Displays, S(44));
            _navApps = CreateNavButton("Apps", "\u27A4", PageId.Apps, S(88));
            _navSettings = CreateNavButton("Settings", "\u2699", PageId.Settings, S(132));

            navWrap.Controls.Add(_navHyper);
            navWrap.Controls.Add(_navDisplays);
            navWrap.Controls.Add(_navApps);
            navWrap.Controls.Add(_navSettings);

            // Bottom area (fully docked TableLayoutPanel — zero edge clipping!)
            Panel foot = new Panel();
            foot.Dock = DockStyle.Bottom;
            foot.Height = S(150);
            foot.Paint += delegate(object s, PaintEventArgs e)
            {
                using (Pen p = new Pen(Theme.Border))
                    e.Graphics.DrawLine(p, S(14), 0, foot.Width - S(14), 0);
            };

            TableLayoutPanel footGrid = new TableLayoutPanel();
            footGrid.Dock = DockStyle.Fill;
            footGrid.Padding = P(14, 14, 14, 14);
            footGrid.ColumnCount = 1;
            footGrid.RowCount = 3;
            footGrid.RowStyles.Add(new RowStyle(SizeType.Absolute, S(34)));
            footGrid.RowStyles.Add(new RowStyle(SizeType.Absolute, S(36)));
            footGrid.RowStyles.Add(new RowStyle(SizeType.Absolute, S(44)));

            _sideAwakePill = new PillBadge();
            _sideAwakePill.Text = "Awake: Off";
            _sideAwakePill.FillColor = Theme.CardBg;
            _sideAwakePill.StrokeColor = Theme.BorderStrong;
            _sideAwakePill.ForeColor = Theme.TextSecondary;
            _sideAwakePill.Dock = DockStyle.Fill;
            _sideAwakePill.Margin = P(0, 0, 0, 6);
            _sideAwakePill.Cursor = Cursors.Hand;
            _sideAwakePill.Click += delegate { ToggleAlwaysAwake(); };
            footGrid.Controls.Add(_sideAwakePill, 0, 0);

            _sideHyperPill = new PillBadge();
            _sideHyperPill.Text = "Hyper Active";
            _sideHyperPill.FillColor = Theme.GreenSoft;
            _sideHyperPill.ForeColor = Theme.Green;
            _sideHyperPill.Dock = DockStyle.Fill;
            _sideHyperPill.Margin = P(0, 0, 0, 8);
            footGrid.Controls.Add(_sideHyperPill, 0, 1);

            TableLayoutPanel footBtns = new TableLayoutPanel();
            footBtns.Dock = DockStyle.Fill;
            footBtns.Margin = Padding.Empty;
            footBtns.ColumnCount = 2;
            footBtns.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 55f));
            footBtns.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 45f));

            Button btnHide = Theme.CreateButton("Hide", false);
            btnHide.Dock = DockStyle.Fill;
            btnHide.AutoSize = false;
            btnHide.Margin = P(0, 2, 5, 2);
            btnHide.Click += delegate { HideToTray(); };
            footBtns.Controls.Add(btnHide, 0, 0);

            Button btnQuit = Theme.CreateButton("Quit", false, true);
            btnQuit.Dock = DockStyle.Fill;
            btnQuit.AutoSize = false;
            btnQuit.Margin = P(5, 2, 0, 2);
            btnQuit.Click += delegate { QuitApp(); };
            footBtns.Controls.Add(btnQuit, 1, 0);

            footGrid.Controls.Add(footBtns, 0, 2);
            foot.Controls.Add(footGrid);

            side.Controls.Add(navWrap);
            side.Controls.Add(foot);
            side.Controls.Add(brand);
            return side;
        }

        private SidebarNavButton CreateNavButton(string text, string glyph, PageId page, int y)
        {
            SidebarNavButton btn = new SidebarNavButton();
            btn.Text = text;
            btn.Glyph = glyph;
            // Prevent WinForms mnemonic stripping on nav/sidebar buttons too
            btn.Location = new Point(0, y);
            btn.Size = new Size(S(224), S(40));
            btn.Anchor = AnchorStyles.Top | AnchorStyles.Left | AnchorStyles.Right;
            btn.Click += delegate { SwitchPage(page); };
            return btn;
        }

        private void SwitchPage(PageId page)
        {
            _activePage = page;
            _pageHyper.Visible = (page == PageId.HyperKey);
            _pageDisplays.Visible = (page == PageId.Displays);
            _pageApps.Visible = (page == PageId.Apps);
            _pageSettings.Visible = (page == PageId.Settings);

            _navHyper.Active = (page == PageId.HyperKey);
            _navDisplays.Active = (page == PageId.Displays);
            _navApps.Active = (page == PageId.Apps);
            _navSettings.Active = (page == PageId.Settings);

            if (page == PageId.HyperKey) UpdateHyperStatusUi();
            if (page == PageId.Displays) { ResizePresetColumns(); ResizeMonitorColumns(); }
            if (page == PageId.Apps) { ResizeAppColumns(); }
        }

        private Panel CreatePageShell(string title, string subtitle, out TableLayoutPanel body)
        {
            Panel page = new Panel();
            page.Dock = DockStyle.Fill;
            page.BackColor = Theme.WindowBg;
            page.Padding = P(28, 22, 28, 18);

            TableLayoutPanel grid = new TableLayoutPanel();
            grid.Dock = DockStyle.Fill;
            grid.ColumnCount = 1;
            grid.RowCount = 2;
            grid.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            grid.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            page.Controls.Add(grid);

            FlowLayoutPanel hdr = new FlowLayoutPanel();
            hdr.FlowDirection = FlowDirection.TopDown;
            hdr.WrapContents = false;
            hdr.AutoSize = true;
            hdr.Dock = DockStyle.Top;
            hdr.Margin = P(0, 0, 0, 14);

            Label lblT = Theme.CreateLabel(title, Theme.FontTitle, Theme.TextPrimary);
            lblT.Margin = Padding.Empty;
            hdr.Controls.Add(lblT);

            Label lblS = Theme.CreateLabel(subtitle, Theme.FontBody, Theme.TextSecondary);
            lblS.Margin = P(2, 4, 0, 0);
            hdr.Controls.Add(lblS);
            grid.Controls.Add(hdr, 0, 0);

            body = new TableLayoutPanel();
            body.Dock = DockStyle.Fill;
            body.ColumnCount = 1;
            grid.Controls.Add(body, 0, 1);

            return page;
        }

        // ==================== PAGE 1: HYPER KEY ====================
        private Panel BuildHyperKeyPage()
        {
            TableLayoutPanel body;
            Panel page = CreatePageShell("Hyper Key", "Turn CapsLock into a customizable dual-role modifier with smart game exclusions.", out body);
            body.RowCount = 3;
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));

            // Card 1: Core Toggle & Live Status
            RoundedCardPanel cardTop = new RoundedCardPanel { Dock = DockStyle.Top, Height = S(98), Padding = P(20, 14, 20, 14), Margin = P(0, 0, 0, 14) };
            TableLayoutPanel topGrid = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 2 };
            topGrid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            topGrid.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            topGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 50f));
            topGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 50f));

            _chkHyperEnabled = Theme.CreateCheck("Enable CapsLock Hyper Key", true);
            _chkHyperEnabled.Anchor = AnchorStyles.Left;
            _chkHyperEnabled.Checked = _config.HyperKeyEnabled;
            _chkHyperEnabled.CheckedChanged += delegate
            {
                if (_suppressHyperUi) return;
                _config.HyperKeyEnabled = _chkHyperEnabled.Checked;
                SaveConfigQuietly();
                if (_hyperEngine != null) _hyperEngine.SyncWithConfig();
                UpdateHyperStatusUi();
                RebuildTrayMenu();
                UpdateStatus(_config.HyperKeyEnabled ? "Hyper Key enabled." : "Hyper Key paused.");
            };
            topGrid.Controls.Add(_chkHyperEnabled, 0, 0);

            _pillHyperStatus = new PillBadge { Size = new Size(S(210), S(28)), Anchor = AnchorStyles.Right };
            topGrid.Controls.Add(_pillHyperStatus, 1, 0);

            _chkHyperFullscreen = Theme.CreateCheck("Auto-pause in fullscreen apps && games");
            _chkHyperFullscreen.ForeColor = Theme.TextSecondary;
            _chkHyperFullscreen.Anchor = AnchorStyles.Left;
            _chkHyperFullscreen.Checked = _config.HyperKeyPauseInFullscreen;
            _chkHyperFullscreen.CheckedChanged += delegate
            {
                if (_suppressHyperUi) return;
                _config.HyperKeyPauseInFullscreen = _chkHyperFullscreen.Checked;
                SaveConfigQuietly();
                UpdateHyperStatusUi();
                RebuildTrayMenu();
            };
            topGrid.Controls.Add(_chkHyperFullscreen, 0, 1);

            Label lblRayTip = Theme.CreateLabel("Tip: turn off Raycast's Hyper Key toggle", Theme.FontSmall, Theme.TextMuted);
            lblRayTip.Anchor = AnchorStyles.Right;
            topGrid.Controls.Add(lblRayTip, 1, 1);

            cardTop.Controls.Add(topGrid);
            body.Controls.Add(cardTop, 0, 0);

            // Card 2: Modifier Chord + Tap Behavior (side-by-side responsive!)
            TableLayoutPanel midRow = new TableLayoutPanel { Dock = DockStyle.Top, Height = S(142), ColumnCount = 2, Margin = P(0, 0, 0, 14) };
            midRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 54f));
            midRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 46f));

            // Left: Hold Chord (toggle Shift ON/OFF!)
            RoundedCardPanel cardChord = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(20, 14, 20, 14), Margin = P(0, 0, 7, 0) };
            TableLayoutPanel chordGrid = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 3 };
            chordGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            chordGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            chordGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));

            chordGrid.Controls.Add(Theme.CreateLabel("Hold Modifier Chord", Theme.FontCardTitle, Theme.TextPrimary), 0, 0);

            FlowLayoutPanel modsFlow = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.LeftToRight, WrapContents = true, Padding = P(0, 12, 0, 4) };
            _chkModCtrl = MakeModCheck("Ctrl", _config.HyperKeyModCtrl);
            _chkModAlt = MakeModCheck("Alt", _config.HyperKeyModAlt);
            _chkModShift = MakeModCheck("Shift", _config.HyperKeyModShift);
            _chkModWin = MakeModCheck("Win", _config.HyperKeyModWin);
            modsFlow.Controls.AddRange(new Control[] { _chkModCtrl, _chkModAlt, _chkModShift, _chkModWin });
            chordGrid.Controls.Add(modsFlow, 0, 1);

            FlowLayoutPanel previewFlow = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, FlowDirection = FlowDirection.LeftToRight };
            Label lblSends = Theme.CreateLabel("Sends:", Theme.FontSmall, Theme.TextMuted);
            lblSends.Margin = P(0, 6, 8, 0);
            _pillChordPreview = new PillBadge { FillColor = Theme.AccentSoft, StrokeColor = Theme.Accent, ForeColor = Theme.Cyan, Size = new Size(S(210), S(26)) };
            previewFlow.Controls.Add(lblSends);
            previewFlow.Controls.Add(_pillChordPreview);
            chordGrid.Controls.Add(previewFlow, 0, 2);

            cardChord.Controls.Add(chordGrid);
            midRow.Controls.Add(cardChord, 0, 0);

            // Right: Tap Action & Timeout
            RoundedCardPanel cardTap = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(20, 14, 20, 14), Margin = P(7, 0, 0, 0) };
            TableLayoutPanel tapGrid = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 3 };
            tapGrid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 44f));
            tapGrid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 56f));
            tapGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            tapGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 50f));
            tapGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 50f));

            Label lblTapHdr = Theme.CreateLabel("Tap Behavior", Theme.FontCardTitle, Theme.TextPrimary);
            tapGrid.SetColumnSpan(lblTapHdr, 2);
            tapGrid.Controls.Add(lblTapHdr, 0, 0);

            Label lblOnTap = Theme.CreateLabel("Quick tap:", Theme.FontBody, Theme.TextSecondary);
            lblOnTap.Anchor = AnchorStyles.Left;
            tapGrid.Controls.Add(lblOnTap, 0, 1);

            _cmbTapAction = new ComboBox();
            _cmbTapAction.DropDownStyle = ComboBoxStyle.DropDownList;
            _cmbTapAction.FlatStyle = FlatStyle.Flat;
            _cmbTapAction.BackColor = Theme.InputBg;
            _cmbTapAction.ForeColor = Theme.TextPrimary;
            _cmbTapAction.Font = Theme.FontBody;
            _cmbTapAction.Dock = DockStyle.Fill;
            _cmbTapAction.Margin = P(0, 8, 0, 0);
            _cmbTapAction.Items.Add(new TapActionItem("CapsLock", "Toggle Caps Lock"));
            _cmbTapAction.Items.Add(new TapActionItem("Escape", "Send Escape"));
            _cmbTapAction.Items.Add(new TapActionItem("None", "Do nothing (hold only)"));
            SelectTapAction(_config.HyperKeyTapAction);
            _cmbTapAction.SelectedIndexChanged += delegate
            {
                if (_suppressHyperUi) return;
                TapActionItem it = _cmbTapAction.SelectedItem as TapActionItem;
                if (it != null) { _config.HyperKeyTapAction = it.Value; SaveConfigQuietly(); }
            };
            tapGrid.Controls.Add(_cmbTapAction, 1, 1);

            Label lblMs = Theme.CreateLabel("Timeout (ms):", Theme.FontBody, Theme.TextSecondary);
            lblMs.Anchor = AnchorStyles.Left;
            tapGrid.Controls.Add(lblMs, 0, 2);

            _numHyperTimeout = new NumericUpDown();
            _numHyperTimeout.Minimum = 80;
            _numHyperTimeout.Maximum = 800;
            _numHyperTimeout.Increment = 10;
            _numHyperTimeout.Value = Math.Max(80, Math.Min(800, _config.HyperKeyTapTimeoutMs));
            _numHyperTimeout.BackColor = Theme.InputBg;
            _numHyperTimeout.ForeColor = Theme.TextPrimary;
            _numHyperTimeout.BorderStyle = BorderStyle.FixedSingle;
            _numHyperTimeout.Font = Theme.FontBody;
            _numHyperTimeout.Dock = DockStyle.Fill;
            _numHyperTimeout.Margin = P(0, 8, 0, 0);
            _numHyperTimeout.ValueChanged += delegate
            {
                if (_suppressHyperUi) return;
                _config.HyperKeyTapTimeoutMs = (int)_numHyperTimeout.Value;
                SaveConfigQuietly();
            };
            tapGrid.Controls.Add(_numHyperTimeout, 1, 2);

            cardTap.Controls.Add(tapGrid);
            midRow.Controls.Add(cardTap, 1, 0);
            body.Controls.Add(midRow, 0, 1);

            // Card 3: Game & App Exclusions (fills all remaining vertical space!)
            RoundedCardPanel cardExcl = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(20, 16, 20, 16) };
            TableLayoutPanel exclGrid = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 4 };
            exclGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            exclGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            exclGrid.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            exclGrid.RowStyles.Add(new RowStyle(SizeType.AutoSize));

            FlowLayoutPanel exHdr = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true, FlowDirection = FlowDirection.LeftToRight, WrapContents = true, Margin = P(0, 0, 0, 8) };
            Label exTitle = Theme.CreateLabel("Excluded Games && Apps", Theme.FontCardTitle, Theme.TextPrimary);
            exTitle.Margin = P(0, 0, 12, 2);
            Label exSub = Theme.CreateLabel("CapsLock passes through untouched — zero synthetic keys sent.", Theme.FontSmall, Theme.TextMuted);
            exSub.Margin = P(0, 2, 0, 2);
            exHdr.Controls.Add(exTitle);
            exHdr.Controls.Add(exSub);
            exclGrid.Controls.Add(exHdr, 0, 0);

            // Inline add bar
            TableLayoutPanel addBar = new TableLayoutPanel { Dock = DockStyle.Top, Height = S(40), ColumnCount = 4, Margin = P(0, 2, 0, 10) };
            addBar.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            addBar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            addBar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            addBar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            RoundedCardPanel txtWrap = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 7f, Dock = DockStyle.Fill, Padding = P(10, 8, 10, 6), Margin = P(0, 0, 8, 2) };
            _txtManualExe = new TextBox { Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, BackColor = Theme.InputBg, ForeColor = Theme.TextPrimary, Font = Theme.FontBody };
            _txtManualExe.KeyDown += delegate(object s, KeyEventArgs e)
            {
                if (e.KeyCode == Keys.Enter)
                {
                    e.SuppressKeyPress = true;
                    AddManualFromBox();
                }
            };
            txtWrap.Controls.Add(_txtManualExe);
            addBar.Controls.Add(txtWrap, 0, 0);

            Button btnAddManual = Theme.CreateButton("Add .exe", false);
            btnAddManual.Height = S(34);
            btnAddManual.Margin = P(0, 1, 8, 0);
            btnAddManual.Click += delegate { AddManualFromBox(); };
            addBar.Controls.Add(btnAddManual, 1, 0);

            Button btnAddRunning = Theme.CreateButton("Pick Process...", true);
            btnAddRunning.Height = S(34);
            btnAddRunning.Margin = P(0, 1, 8, 0);
            btnAddRunning.Click += BtnHyperAddRunning_Click;
            addBar.Controls.Add(btnAddRunning, 2, 0);

            InitCommonGamesMenu();
            Button btnCommon = Theme.CreateButton("Common Games \u25BE", false);
            btnCommon.Height = S(34);
            btnCommon.Margin = P(0, 1, 0, 0);
            btnCommon.Click += delegate { _commonGamesMenu.Show(btnCommon, new Point(0, btnCommon.Height + 2)); };
            addBar.Controls.Add(btnCommon, 3, 0);
            exclGrid.Controls.Add(addBar, 0, 1);

            // Owner-drawn dark exclusion list
            RoundedCardPanel lstWrap = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 8f, Dock = DockStyle.Fill, Padding = P(4, 4, 4, 4) };
            _lstHyperExclusions = new ListBox();
            _lstHyperExclusions.Dock = DockStyle.Fill;
            _lstHyperExclusions.BorderStyle = BorderStyle.None;
            _lstHyperExclusions.BackColor = Theme.InputBg;
            _lstHyperExclusions.ForeColor = Theme.TextPrimary;
            _lstHyperExclusions.DrawMode = DrawMode.OwnerDrawFixed;
            _lstHyperExclusions.ItemHeight = S(32);
            _lstHyperExclusions.DrawItem += LstExclusions_DrawItem;
            _lstHyperExclusions.SelectedIndexChanged += delegate { _btnHyperRemove.Enabled = _lstHyperExclusions.SelectedIndex >= 0; };
            _lstHyperExclusions.KeyDown += delegate(object s, KeyEventArgs e) { if (e.KeyCode == Keys.Delete) RemoveSelectedExclusion(); };
            lstWrap.Controls.Add(_lstHyperExclusions);
            exclGrid.Controls.Add(lstWrap, 0, 2);

            // Bottom row
            TableLayoutPanel exFoot = new TableLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, Margin = new Padding(0, 10, 0, 0), ColumnCount = 2 };
            exFoot.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            exFoot.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            Label lblHint = Theme.CreateLabel("Type an exe (e.g. cs2.exe) + Enter, or use Pick Process to search all running apps.", Theme.FontSmall, Theme.TextMuted);
            lblHint.Anchor = AnchorStyles.Left;
            exFoot.Controls.Add(lblHint, 0, 0);

            _btnHyperRemove = Theme.CreateButton("Remove Selected", false, true);
            _btnHyperRemove.Enabled = false;
            _btnHyperRemove.ForeColor = Theme.TextMuted;
            _btnHyperRemove.BackColor = Theme.InputBg;
            _btnHyperRemove.Click += delegate { RemoveSelectedExclusion(); };
            exFoot.Controls.Add(_btnHyperRemove, 1, 0);
            exclGrid.Controls.Add(exFoot, 0, 3);

            cardExcl.Controls.Add(exclGrid);
            body.Controls.Add(cardExcl, 0, 2);

            UpdateChordPreview();
            RefreshHyperExclusionsList();
            return page;
        }

        private CheckBox MakeModCheck(string label, bool initial)
        {
            CheckBox c = Theme.CreateCheck(label, true);
            c.Checked = initial;
            c.Margin = new Padding(0, 0, 18, 6);
            c.CheckedChanged += delegate
            {
                if (_suppressHyperUi) return;
                _config.HyperKeyModCtrl = _chkModCtrl.Checked;
                _config.HyperKeyModAlt = _chkModAlt.Checked;
                _config.HyperKeyModShift = _chkModShift.Checked;
                _config.HyperKeyModWin = _chkModWin.Checked;
                SaveConfigQuietly();
                UpdateChordPreview();
                RebuildTrayMenu();
                UpdateStatus("Hyper Key chord updated: " + _config.FormatHyperChord());
            };
            return c;
        }

        private void SelectTapAction(string val)
        {
            for (int i = 0; i < _cmbTapAction.Items.Count; i++)
            {
                TapActionItem it = _cmbTapAction.Items[i] as TapActionItem;
                if (it != null && string.Equals(it.Value, val, StringComparison.OrdinalIgnoreCase))
                {
                    _cmbTapAction.SelectedIndex = i;
                    return;
                }
            }
            _cmbTapAction.SelectedIndex = 0;
        }

        private void UpdateChordPreview()
        {
            if (_pillChordPreview == null) return;
            string chord = _config.FormatHyperChord();
            _pillChordPreview.Text = chord;
            bool empty = chord == "None";
            _pillChordPreview.FillColor = empty ? Theme.AmberSoft : Theme.AccentSoft;
            _pillChordPreview.StrokeColor = empty ? Theme.Amber : Theme.Accent;
            _pillChordPreview.ForeColor = empty ? Theme.Amber : Theme.Cyan;
            _pillChordPreview.Width = Math.Max(90, TextRenderer.MeasureText(chord, Theme.FontPill).Width + 24);
            _pillChordPreview.Invalidate();
        }

        private void InitCommonGamesMenu()
        {
            _commonGamesMenu = new ContextMenuStrip();
            _commonGamesMenu.Renderer = Theme.CreateDarkMenuRenderer();
            _commonGamesMenu.BackColor = Theme.CardBg;
            _commonGamesMenu.ForeColor = Theme.TextPrimary;

            string[,] games = new string[,]
            {
                { "VALORANT", "VALORANT-Win64-Shipping.exe" },
                { "Counter-Strike 2", "cs2.exe" },
                { "League of Legends", "League of Legends.exe" },
                { "Apex Legends", "r5apex.exe" },
                { "Fortnite", "FortniteClient-Win64-Shipping.exe" },
                { "Overwatch 2", "Overwatch.exe" },
                { "Elden Ring", "eldenring.exe" },
                { "Cyberpunk 2077", "Cyberpunk2077.exe" },
                { "Rocket League", "RocketLeague.exe" },
                { "Minecraft (Java)", "javaw.exe" }
            };
            for (int i = 0; i < games.GetLength(0); i++)
            {
                string label = games[i, 0];
                string exe = games[i, 1];
                ToolStripMenuItem mi = new ToolStripMenuItem(label + "  (" + exe + ")");
                mi.ForeColor = Theme.TextPrimary;
                string captured = exe;
                mi.Click += delegate { AddHyperExclusion(captured); };
                _commonGamesMenu.Items.Add(mi);
            }
        }

        private void LstExclusions_DrawItem(object sender, DrawItemEventArgs e)
        {
            if (e.Index < 0 || e.Index >= _lstHyperExclusions.Items.Count) return;
            bool sel = (e.State & DrawItemState.Selected) == DrawItemState.Selected;
            Color bg = sel ? Theme.AccentSoft : (e.Index % 2 == 0 ? Theme.InputBg : Color.FromArgb(20, 24, 34));
            using (SolidBrush b = new SolidBrush(bg)) e.Graphics.FillRectangle(b, e.Bounds);

            string text = _lstHyperExclusions.Items[e.Index].ToString();
            Rectangle r = new Rectangle(e.Bounds.X + 12, e.Bounds.Y, e.Bounds.Width - 20, e.Bounds.Height);
            TextRenderer.DrawText(e.Graphics, "\u25CF", new Font("Segoe UI", 6.5f), new Rectangle(e.Bounds.X + 10, e.Bounds.Y, 16, e.Bounds.Height), sel ? Theme.Cyan : Theme.Amber, TextFormatFlags.VerticalCenter | TextFormatFlags.Left);
            TextRenderer.DrawText(e.Graphics, text, Theme.FontMono, new Rectangle(e.Bounds.X + 26, e.Bounds.Y, r.Width - 16, e.Bounds.Height), Theme.TextPrimary, TextFormatFlags.VerticalCenter | TextFormatFlags.Left | TextFormatFlags.EndEllipsis);
        }

        private void AddManualFromBox()
        {
            string raw = (_txtManualExe.Text ?? "").Trim();
            if (string.IsNullOrEmpty(raw)) return;
            AddHyperExclusion(raw);
            _txtManualExe.Clear();
        }

        private void BtnHyperAddRunning_Click(object sender, EventArgs e)
        {
            using (ExclusionPickerForm dlg = new ExclusionPickerForm(_config.HyperKeyExcludedApps))
            {
                if (dlg.ShowDialog(this) == DialogResult.OK && dlg.SelectedExes.Count > 0)
                {
                    int added = 0;
                    for (int i = 0; i < dlg.SelectedExes.Count; i++)
                    {
                        if (AddHyperExclusionInternal(dlg.SelectedExes[i])) added++;
                    }
                    if (added > 0)
                    {
                        SaveConfigQuietly();
                        if (_hyperEngine != null) _hyperEngine.ReloadExclusions();
                        RefreshHyperExclusionsList();
                        UpdateStatus("Added " + added + " exclusion(s).");
                    }
                }
            }
        }

        private bool AddHyperExclusionInternal(string raw)
        {
            string norm = HyperKeyEngine.NormalizeExeName(raw);
            if (string.IsNullOrEmpty(norm)) return false;
            if (_config.HyperKeyExcludedApps == null) _config.HyperKeyExcludedApps = new List<string>();
            for (int i = 0; i < _config.HyperKeyExcludedApps.Count; i++)
            {
                if (string.Equals(_config.HyperKeyExcludedApps[i], norm, StringComparison.OrdinalIgnoreCase)) return false;
            }
            _config.HyperKeyExcludedApps.Add(norm);
            return true;
        }

        private void AddHyperExclusion(string raw)
        {
            string norm = HyperKeyEngine.NormalizeExeName(raw);
            if (string.IsNullOrEmpty(norm)) return;
            if (!AddHyperExclusionInternal(norm))
            {
                UpdateStatus("Already excluded: " + norm);
                return;
            }
            SaveConfigQuietly();
            if (_hyperEngine != null) _hyperEngine.ReloadExclusions();
            RefreshHyperExclusionsList();
            UpdateStatus("Excluded from Hyper Key: " + norm);
        }

        private void RemoveSelectedExclusion()
        {
            if (_lstHyperExclusions.SelectedIndex < 0) return;
            string removed = _lstHyperExclusions.SelectedItem.ToString();
            _config.HyperKeyExcludedApps.RemoveAt(_lstHyperExclusions.SelectedIndex);
            SaveConfigQuietly();
            if (_hyperEngine != null) _hyperEngine.ReloadExclusions();
            RefreshHyperExclusionsList();
            UpdateStatus("Removed exclusion: " + removed);
        }

        private void RefreshHyperExclusionsList()
        {
            if (_lstHyperExclusions == null) return;
            _lstHyperExclusions.BeginUpdate();
            _lstHyperExclusions.Items.Clear();
            if (_config.HyperKeyExcludedApps != null)
            {
                for (int i = 0; i < _config.HyperKeyExcludedApps.Count; i++)
                    _lstHyperExclusions.Items.Add(_config.HyperKeyExcludedApps[i]);
            }
            _lstHyperExclusions.EndUpdate();
            _btnHyperRemove.Enabled = _lstHyperExclusions.SelectedIndex >= 0;
            UpdateHyperStatusUi();
        }

        private void UpdateHyperStatusUi()
        {
            if (_hyperEngine == null) return;
            HyperKeyStatus st = _hyperEngine.GetCurrentStatus();
            string text;
            Color fg, bg, border;
            if (!st.Enabled)
            {
                text = "Paused";
                fg = Theme.Amber; bg = Theme.AmberSoft; border = Color.FromArgb(110, 82, 24);
            }
            else if (st.IsPaused)
            {
                text = st.Reason;
                fg = Theme.Amber; bg = Theme.AmberSoft; border = Color.FromArgb(110, 82, 24);
            }
            else
            {
                text = "Active  \u00B7  " + _config.FormatHyperChord();
                fg = Theme.Green; bg = Theme.GreenSoft; border = Color.FromArgb(30, 92, 74);
            }

            if (_pillHyperStatus != null)
            {
                _pillHyperStatus.Text = text;
                _pillHyperStatus.ForeColor = fg;
                _pillHyperStatus.FillColor = bg;
                _pillHyperStatus.StrokeColor = border;
                _pillHyperStatus.Width = Math.Min(300, Math.Max(110, TextRenderer.MeasureText(text, Theme.FontPill).Width + 24));
                _pillHyperStatus.Invalidate();
            }
            if (_sideHyperPill != null)
            {
                _sideHyperPill.Text = !st.Enabled ? "Hyper Paused" : (st.IsPaused ? "Bypassed" : "Hyper Active");
                _sideHyperPill.ForeColor = fg;
                _sideHyperPill.FillColor = bg;
                _sideHyperPill.StrokeColor = border;
                _sideHyperPill.Invalidate();
            }
            if (_trayIcon != null)
            {
                _trayIcon.Icon = (st.Enabled && !st.IsPaused) ? _iconActive : _iconPaused;
            }
        }

        // ==================== PAGE 2: DISPLAYS & PRESETS (UNIFIED) ====================
        private Panel BuildDisplaysPage()
        {
            TableLayoutPanel body;
            Panel page = CreatePageShell("Displays", "Manage saved multi-monitor presets, rename screens, and bind quick-switch keys.", out body);
            body.RowCount = 2;
            body.RowStyles.Add(new RowStyle(SizeType.Percent, 48f));
            body.RowStyles.Add(new RowStyle(SizeType.Percent, 52f));

            // ---- Top Card: Presets + Cycle Shortcut ----
            RoundedCardPanel cardPresets = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(18, 14, 18, 12), Margin = P(0, 0, 0, 12) };
            TableLayoutPanel pg = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 4 };
            pg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(28)));
            pg.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            pg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(44)));
            pg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(40)));

            FlowLayoutPanel pHdr = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.LeftToRight, WrapContents = false, Margin = Padding.Empty };
            Label pTitle = Theme.CreateLabel("Presets", Theme.FontCardTitle, Theme.TextPrimary);
            pTitle.Margin = P(0, 0, 12, 0);
            Label pSub = Theme.CreateLabel("Save desk/TV setups and cycle them with one shortcut.", Theme.FontSmall, Theme.TextMuted);
            pSub.Margin = P(0, 2, 0, 0);
            pHdr.Controls.Add(pTitle);
            pHdr.Controls.Add(pSub);
            pg.Controls.Add(pHdr, 0, 0);

            RoundedCardPanel plw = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 8f, Dock = DockStyle.Fill, Padding = new Padding(1), Margin = P(0, 2, 0, 0) };
            _presetList = CreateDarkListView();
            _presetList.Columns.Add("Preset", 140);
            _presetList.Columns.Add("Displays", 240);
            _presetList.Columns.Add("Cycle", 60);
            _presetList.Columns.Add("Shortcut", 110);
            _presetList.SelectedIndexChanged += delegate { UpdatePresetButtons(); };
            _presetList.DoubleClick += delegate { ExecuteApplySelectedPreset(); };
            _presetList.Resize += delegate { ResizePresetColumns(); };
            plw.Controls.Add(_presetList);
            pg.Controls.Add(plw, 0, 1);

            FlowLayoutPanel pBtns = new FlowLayoutPanel { Dock = DockStyle.Fill, WrapContents = false, Padding = P(0, 10, 0, 0), Margin = Padding.Empty };
            _btnApplyPreset = Theme.CreateButton("Apply", true);
            _btnApplyPreset.Height = S(31);
            _btnApplyPreset.Margin = P(0, 0, 8, 0);
            _btnApplyPreset.Click += delegate { ExecuteApplySelectedPreset(); };
            Button btnNew = Theme.CreateButton("New Preset", false);
            btnNew.Height = S(31);
            btnNew.Margin = P(0, 0, 8, 0);
            btnNew.Click += delegate { OpenPresetEditor(null); };
            _btnEditPreset = Theme.CreateButton("Edit", false);
            _btnEditPreset.Height = S(31);
            _btnEditPreset.Margin = P(0, 0, 8, 0);
            _btnEditPreset.Click += delegate { DisplayPreset s = GetSelectedPreset(); if (s != null) OpenPresetEditor(s); };
            Button btnSaveCur = Theme.CreateButton("Save Current", false);
            btnSaveCur.Height = S(31);
            btnSaveCur.Margin = P(0, 0, 8, 0);
            btnSaveCur.Click += BtnSaveCurrentPreset_Click;
            _btnDeletePreset = Theme.CreateButton("Delete", false, true);
            _btnDeletePreset.Height = S(31);
            _btnDeletePreset.Click += BtnDeletePreset_Click;
            pBtns.Controls.AddRange(new Control[] { _btnApplyPreset, btnNew, _btnEditPreset, btnSaveCur, _btnDeletePreset });
            pg.Controls.Add(pBtns, 0, 2);

            TableLayoutPanel cRow = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 4, Margin = Padding.Empty, Padding = P(0, 4, 0, 0) };
            cRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            cRow.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, S(160)));
            cRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            cRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            Label lblCL = Theme.CreateLabel("Cycle shortcut:", Theme.FontSmall, Theme.TextSecondary);
            lblCL.Anchor = AnchorStyles.Left;
            lblCL.Margin = P(0, 0, 10, 0);
            cRow.Controls.Add(lblCL, 0, 0);
            _lblCycleHotkeyValue = new Label { Dock = DockStyle.Fill, BackColor = Theme.InputBg, ForeColor = Theme.Cyan, Font = Theme.FontPill, TextAlign = ContentAlignment.MiddleCenter, Margin = P(0, 2, 8, 2) };
            _lblCycleHotkeyValue.Text = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);
            cRow.Controls.Add(_lblCycleHotkeyValue, 1, 0);
            _btnSetCycleHotkey = Theme.CreateButton("Set", false);
            _btnSetCycleHotkey.Height = S(29);
            _btnSetCycleHotkey.Margin = P(0, 2, 6, 2);
            _btnSetCycleHotkey.Click += delegate { if (_recordTarget == RecordTarget.Cycle) StopRecording(false); else StartRecording(RecordTarget.Cycle); };
            cRow.Controls.Add(_btnSetCycleHotkey, 2, 0);
            Button btnClearC = Theme.CreateButton("Clear", false);
            btnClearC.Height = S(29);
            btnClearC.Margin = P(0, 2, 0, 2);
            btnClearC.Click += delegate { ClearHotkey(RecordTarget.Cycle); };
            cRow.Controls.Add(btnClearC, 3, 0);
            pg.Controls.Add(cRow, 0, 3);

            cardPresets.Controls.Add(pg);
            body.Controls.Add(cardPresets, 0, 0);

            // ---- Bottom Card: Connected Displays + Quick Toggle Shortcut ----
            RoundedCardPanel cardMons = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(18, 14, 18, 12) };
            TableLayoutPanel mg = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 4 };
            mg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(28)));
            mg.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            mg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(44)));
            mg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(40)));

            FlowLayoutPanel mHdr = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.LeftToRight, WrapContents = false, Margin = Padding.Empty };
            Label mTitle = Theme.CreateLabel("Monitors && Quick Toggle", Theme.FontCardTitle, Theme.TextPrimary);
            mTitle.Margin = P(0, 0, 12, 0);
            Label mSub = Theme.CreateLabel("Check displays to toggle together, or rename (e.g. \"Gaming TV\").", Theme.FontSmall, Theme.TextMuted);
            mSub.Margin = P(0, 2, 0, 0);
            mHdr.Controls.Add(mTitle);
            mHdr.Controls.Add(mSub);
            mg.Controls.Add(mHdr, 0, 0);

            RoundedCardPanel mlw = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 8f, Dock = DockStyle.Fill, Padding = new Padding(1), Margin = P(0, 2, 0, 0) };
            _monitorList = CreateDarkListView();
            _monitorList.CheckBoxes = true;
            _monitorList.Columns.Add("Display", 230);
            _monitorList.Columns.Add("Port / Resolution", 190);
            _monitorList.Columns.Add("Status", 90);
            _monitorList.ItemChecked += MonitorList_ItemChecked;
            _monitorList.SelectedIndexChanged += delegate { UpdateMonitorActionButtons(); };
            _monitorList.Resize += delegate { ResizeMonitorColumns(); };
            mlw.Controls.Add(_monitorList);
            mg.Controls.Add(mlw, 0, 1);

            FlowLayoutPanel mBtns = new FlowLayoutPanel { Dock = DockStyle.Fill, WrapContents = false, Padding = P(0, 10, 0, 0), Margin = Padding.Empty };
            _btnToggleSelected = Theme.CreateButton("Toggle Checked", true);
            _btnToggleSelected.Height = S(31);
            _btnToggleSelected.Margin = P(0, 0, 8, 0);
            _btnToggleSelected.Click += delegate { ExecuteToggleSelected(); };
            _btnTurnOn = Theme.CreateButton("ON", false);
            _btnTurnOn.Height = S(31);
            _btnTurnOn.Margin = P(0, 0, 6, 0);
            _btnTurnOn.Click += delegate { ExecuteSingleAction(true); };
            _btnTurnOff = Theme.CreateButton("OFF", false);
            _btnTurnOff.Height = S(31);
            _btnTurnOff.Margin = P(0, 0, 8, 0);
            _btnTurnOff.Click += delegate { ExecuteSingleAction(false); };
            _btnRename = Theme.CreateButton("Rename", false);
            _btnRename.Height = S(31);
            _btnRename.Margin = P(0, 0, 8, 0);
            _btnRename.Click += BtnRename_Click;
            Button btnRefresh = Theme.CreateButton("Refresh", false);
            btnRefresh.Height = S(31);
            btnRefresh.Margin = P(0, 0, 8, 0);
            btnRefresh.Click += delegate { RefreshMonitors(true); UpdateStatus("Display list refreshed."); };
            _btnForget = Theme.CreateButton("Forget Offline", false, true);
            _btnForget.Height = S(31);
            _btnForget.Enabled = false;
            _btnForget.Click += BtnForget_Click;
            mBtns.Controls.AddRange(new Control[] { _btnToggleSelected, _btnTurnOn, _btnTurnOff, _btnRename, btnRefresh, _btnForget });
            mg.Controls.Add(mBtns, 0, 2);

            TableLayoutPanel qRow = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 4, Margin = Padding.Empty, Padding = P(0, 4, 0, 0) };
            qRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            qRow.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, S(160)));
            qRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            qRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            Label lblQL = Theme.CreateLabel("Toggle shortcut:", Theme.FontSmall, Theme.TextSecondary);
            lblQL.Anchor = AnchorStyles.Left;
            lblQL.Margin = P(0, 0, 10, 0);
            qRow.Controls.Add(lblQL, 0, 0);
            _lblQuickHotkeyValue = new Label { Dock = DockStyle.Fill, BackColor = Theme.InputBg, ForeColor = Theme.Cyan, Font = Theme.FontPill, TextAlign = ContentAlignment.MiddleCenter, Margin = P(0, 2, 8, 2) };
            _lblQuickHotkeyValue.Text = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);
            qRow.Controls.Add(_lblQuickHotkeyValue, 1, 0);
            _btnSetQuickHotkey = Theme.CreateButton("Set", false);
            _btnSetQuickHotkey.Height = S(29);
            _btnSetQuickHotkey.Margin = P(0, 2, 6, 2);
            _btnSetQuickHotkey.Click += delegate { if (_recordTarget == RecordTarget.QuickToggle) StopRecording(false); else StartRecording(RecordTarget.QuickToggle); };
            qRow.Controls.Add(_btnSetQuickHotkey, 2, 0);
            Button btnClearQ = Theme.CreateButton("Clear", false);
            btnClearQ.Height = S(29);
            btnClearQ.Margin = P(0, 2, 0, 2);
            btnClearQ.Click += delegate { ClearHotkey(RecordTarget.QuickToggle); };
            qRow.Controls.Add(btnClearQ, 3, 0);
            mg.Controls.Add(qRow, 0, 3);

            cardMons.Controls.Add(mg);
            body.Controls.Add(cardMons, 0, 1);

            return page;
        }

        // ==================== PAGE 3: APPS LAUNCHER ====================
        private Panel BuildAppsPage()
        {
            TableLayoutPanel body;
            Panel page = CreatePageShell("Apps", "Bind global shortcuts (including Hyper + key) to open or focus any app, folder, or URL.", out body);
            body.RowCount = 1;
            body.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));

            RoundedCardPanel card = new RoundedCardPanel { Dock = DockStyle.Fill, Padding = P(18, 16, 18, 14) };
            TableLayoutPanel ag = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 3 };
            ag.RowStyles.Add(new RowStyle(SizeType.Absolute, S(28)));
            ag.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            ag.RowStyles.Add(new RowStyle(SizeType.Absolute, S(46)));

            FlowLayoutPanel hdr = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.LeftToRight, WrapContents = false, Margin = Padding.Empty };
            Label t = Theme.CreateLabel("App Shortcuts", Theme.FontCardTitle, Theme.TextPrimary);
            t.Margin = P(0, 0, 12, 0);
            Label s = Theme.CreateLabel("Double-click to launch. Already open? Focuses its window instead of opening a duplicate.", Theme.FontSmall, Theme.TextMuted);
            s.Margin = P(0, 2, 0, 0);
            hdr.Controls.Add(t);
            hdr.Controls.Add(s);
            ag.Controls.Add(hdr, 0, 0);

            RoundedCardPanel lw = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 8f, Dock = DockStyle.Fill, Padding = new Padding(1), Margin = P(0, 2, 0, 0) };
            _appList = CreateDarkListView();
            _appList.Columns.Add("App", 160);
            _appList.Columns.Add("Target", 290);
            _appList.Columns.Add("Focus", 66);
            _appList.Columns.Add("Shortcut", 160);
            _appList.SelectedIndexChanged += delegate { UpdateAppButtons(); };
            _appList.DoubleClick += delegate { LaunchSelectedApp(); };
            _appList.Resize += delegate { ResizeAppColumns(); };
            _appList.KeyDown += delegate(object snd, KeyEventArgs e) { if (e.KeyCode == Keys.Delete) DeleteSelectedApp(); };
            lw.Controls.Add(_appList);
            ag.Controls.Add(lw, 0, 1);

            FlowLayoutPanel btns = new FlowLayoutPanel { Dock = DockStyle.Fill, WrapContents = false, Padding = P(0, 12, 0, 0), Margin = Padding.Empty };
            Button btnAdd = Theme.CreateButton("Add Shortcut", true);
            btnAdd.Height = S(32);
            btnAdd.Margin = P(0, 0, 8, 0);
            btnAdd.Click += delegate { OpenAppShortcutEditor(null); };
            _btnAppLaunch = Theme.CreateButton("Launch", false);
            _btnAppLaunch.Height = S(32);
            _btnAppLaunch.Margin = P(0, 0, 8, 0);
            _btnAppLaunch.Click += delegate { LaunchSelectedApp(); };
            _btnAppEdit = Theme.CreateButton("Edit", false);
            _btnAppEdit.Height = S(32);
            _btnAppEdit.Margin = P(0, 0, 8, 0);
            _btnAppEdit.Click += delegate { AppShortcut sel = GetSelectedApp(); if (sel != null) OpenAppShortcutEditor(sel); };
            _btnAppDelete = Theme.CreateButton("Delete", false, true);
            _btnAppDelete.Height = S(32);
            _btnAppDelete.Click += delegate { DeleteSelectedApp(); };
            btns.Controls.AddRange(new Control[] { btnAdd, _btnAppLaunch, _btnAppEdit, _btnAppDelete });
            ag.Controls.Add(btns, 0, 2);

            card.Controls.Add(ag);
            body.Controls.Add(card, 0, 0);

            RefreshAppsList();
            return page;
        }

        private void ResizeAppColumns()
        {
            if (_appList == null || _appList.Columns.Count < 4) return;
            int w = _appList.ClientSize.Width - SystemInformation.VerticalScrollBarWidth - 2;
            if (w < 360) w = _appList.ClientSize.Width - 6;
            int c0 = Math.Max(S(120), (int)(w * 0.22));
            int c2 = S(62);
            int c3 = Math.Max(S(130), (int)(w * 0.24));
            int c1 = Math.Max(S(120), w - c0 - c2 - c3);
            _appList.Columns[0].Width = c0;
            _appList.Columns[1].Width = c1;
            _appList.Columns[2].Width = c2;
            _appList.Columns[3].Width = c3;
        }

        private void RefreshAppsList()
        {
            if (_appList == null) return;
            AppShortcut prev = GetSelectedApp();
            string prevId = prev != null ? prev.Id : null;
            _appList.BeginUpdate();
            _appList.Items.Clear();
            if (_config.AppShortcuts != null)
            {
                for (int i = 0; i < _config.AppShortcuts.Count; i++)
                {
                    AppShortcut a = _config.AppShortcuts[i];
                    ListViewItem it = new ListViewItem(a.Name) { Tag = a };
                    it.SubItems.Add(a.Target);
                    it.SubItems.Add(a.FocusIfRunning ? "Yes" : "No");
                    it.SubItems.Add(a.HotkeyVirtualKey != 0 ? AppConfig.FormatHotkey(a.HotkeyModifiers, a.HotkeyVirtualKey) : "\u2014");
                    it.ForeColor = a.HotkeyVirtualKey != 0 ? Theme.Cyan : Theme.TextSecondary;
                    if (prevId != null && string.Equals(a.Id, prevId, StringComparison.OrdinalIgnoreCase)) it.Selected = true;
                    _appList.Items.Add(it);
                }
            }
            _appList.EndUpdate();
            ResizeAppColumns();
            UpdateAppButtons();
        }

        private AppShortcut GetSelectedApp() { return (_appList != null && _appList.SelectedItems.Count > 0) ? _appList.SelectedItems[0].Tag as AppShortcut : null; }
        private void UpdateAppButtons()
        {
            bool h = GetSelectedApp() != null;
            if (_btnAppLaunch != null) _btnAppLaunch.Enabled = h;
            if (_btnAppEdit != null) _btnAppEdit.Enabled = h;
            if (_btnAppDelete != null) _btnAppDelete.Enabled = h;
        }

        private void OpenAppShortcutEditor(AppShortcut existing)
        {
            UnregisterAllHotkeys();
            try
            {
                using (AppShortcutEditorForm dlg = new AppShortcutEditorForm(existing))
                {
                    if (dlg.ShowDialog(this) == DialogResult.OK && dlg.Result != null)
                    {
                        _config.UpsertAppShortcut(dlg.Result);
                        SaveConfigQuietly();
                        RefreshAppsList();
                        RebuildTrayMenu();
                        UpdateStatus("Saved app shortcut: " + dlg.Result.Name);
                    }
                }
            }
            finally { RegisterAllHotkeys(true); }
        }

        private void DeleteSelectedApp()
        {
            AppShortcut sel = GetSelectedApp();
            if (sel == null) return;
            if (MessageBox.Show(this, "Delete shortcut for '" + sel.Name + "'?", "Confirm Delete", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            _config.DeleteAppShortcut(sel.Id);
            SaveConfigQuietly();
            RefreshAppsList();
            RegisterAllHotkeys(false);
            RebuildTrayMenu();
            UpdateStatus("Deleted app shortcut: " + sel.Name);
        }

        private void LaunchSelectedApp()
        {
            AppShortcut sel = GetSelectedApp();
            if (sel == null) return;
            RunAppShortcutWithFeedback(sel);
        }

        private void RunAppShortcutWithFeedback(AppShortcut item)
        {
            string msg;
            bool ok = ExecuteAppShortcut(item, out msg);
            UpdateStatus(msg);
            if (!ok) ShowBalloon(ToolTipIcon.Warning, "Keystone", msg);
        }

        public static bool ExecuteAppShortcut(AppShortcut item, out string message)
        {
            message = "";
            if (item == null || string.IsNullOrWhiteSpace(item.Target))
            {
                message = "App shortcut target is empty.";
                return false;
            }

            try
            {
                string target = item.Target.Trim();
                // Smart Focus: if target is an .exe and FocusIfRunning is enabled, raise existing window!
                if (item.FocusIfRunning && target.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
                {
                    string procStem = System.IO.Path.GetFileNameWithoutExtension(target);
                    if (!string.IsNullOrEmpty(procStem))
                    {
                        Process[] procs = Process.GetProcessesByName(procStem);
                        for (int i = 0; i < procs.Length; i++)
                        {
                            try
                            {
                                IntPtr hwnd = procs[i].MainWindowHandle;
                                if (hwnd != IntPtr.Zero)
                                {
                                    ForceFocusWindow(hwnd);
                                    message = "Focused " + item.Name + ".";
                                    return true;
                                }
                            }
                            catch { }
                        }
                    }
                }

                ProcessStartInfo psi = new ProcessStartInfo();
                psi.FileName = target;
                psi.UseShellExecute = true;
                if (!string.IsNullOrWhiteSpace(item.Arguments)) psi.Arguments = item.Arguments.Trim();
                try
                {
                    if (System.IO.File.Exists(target))
                        psi.WorkingDirectory = System.IO.Path.GetDirectoryName(target);
                }
                catch { }
                Process.Start(psi);
                message = "Launched " + item.Name + ".";
                return true;
            }
            catch (Exception ex)
            {
                message = "Failed to open " + item.Name + ": " + ex.Message;
                return false;
            }
        }

        private static void ForceFocusWindow(IntPtr hwnd)
        {
            if (IsIconic(hwnd)) ShowWindow(hwnd, SW_RESTORE);
            IntPtr fg = GetForegroundWindow();
            uint dummy;
            uint fgThread = fg != IntPtr.Zero ? GetWindowThreadProcessId(fg, out dummy) : 0;
            uint curThread = GetCurrentThreadId();
            bool attached = false;
            if (fgThread != 0 && fgThread != curThread)
            {
                attached = AttachThreadInput(curThread, fgThread, true);
            }
            try
            {
                SetForegroundWindow(hwnd);
            }
            finally
            {
                if (attached) AttachThreadInput(curThread, fgThread, false);
            }
        }

        // ==================== PAGE 4: SETTINGS ====================
        private Panel BuildSettingsPage()
        {
            TableLayoutPanel body;
            Panel page = CreatePageShell("Settings", "Keep Awake (Caffeinate), startup behavior, notifications, and automation.", out body);
            body.RowCount = 3;
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            body.RowStyles.Add(new RowStyle(SizeType.AutoSize));

            // Card 1: Keep Awake / Caffeinate
            RoundedCardPanel cardAwake = new RoundedCardPanel { Dock = DockStyle.Top, Height = S(142), Padding = P(20, 16, 20, 14), Margin = P(0, 0, 0, 14) };
            TableLayoutPanel ag = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 3 };
            ag.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            ag.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            ag.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            ag.RowStyles.Add(new RowStyle(SizeType.Absolute, S(46)));
            ag.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));

            ag.Controls.Add(Theme.CreateLabel("Keep Awake (Caffeinate)", Theme.FontCardTitle, Theme.TextPrimary), 0, 0);
            _pillAwakeStatus = new PillBadge { Size = new Size(S(160), S(26)), Anchor = AnchorStyles.Right };
            ag.Controls.Add(_pillAwakeStatus, 1, 0);

            FlowLayoutPanel aBtns = new FlowLayoutPanel { Dock = DockStyle.Fill, WrapContents = false, Padding = P(0, 8, 0, 0), Margin = Padding.Empty };
            _btnAwakeOff = MakeAwakeBtn("Off", delegate { SetAwakeOff(); });
            _btnAwakeAlways = MakeAwakeBtn("Always Awake", delegate { SetAwakeAlways(); });
            _btnAwake30 = MakeAwakeBtn("30m", delegate { SetAwakeTimed(30); });
            _btnAwake60 = MakeAwakeBtn("1h", delegate { SetAwakeTimed(60); });
            _btnAwake120 = MakeAwakeBtn("2h", delegate { SetAwakeTimed(120); });
            _btnAwake240 = MakeAwakeBtn("4h", delegate { SetAwakeTimed(240); });
            aBtns.Controls.AddRange(new Control[] { _btnAwakeOff, _btnAwakeAlways, _btnAwake30, _btnAwake60, _btnAwake120, _btnAwake240 });
            ag.SetColumnSpan(aBtns, 2);
            ag.Controls.Add(aBtns, 0, 1);

            _chkAwakeScreenOn = Theme.CreateCheck("Keep screen turned on too (uncheck to let monitor sleep while PC stays awake)");
            _chkAwakeScreenOn.ForeColor = Theme.TextSecondary;
            _chkAwakeScreenOn.Anchor = AnchorStyles.Left;
            _chkAwakeScreenOn.Checked = _config.KeepAwakeKeepScreenOn;
            _chkAwakeScreenOn.CheckedChanged += delegate
            {
                _config.KeepAwakeKeepScreenOn = _chkAwakeScreenOn.Checked;
                SaveConfigQuietly();
                if (_awakeEngine != null) _awakeEngine.Reapply();
                UpdateAwakeUi();
                RebuildTrayMenu();
            };
            ag.SetColumnSpan(_chkAwakeScreenOn, 2);
            ag.Controls.Add(_chkAwakeScreenOn, 0, 2);

            cardAwake.Controls.Add(ag);
            body.Controls.Add(cardAwake, 0, 0);

            RoundedCardPanel cardStart = new RoundedCardPanel { Dock = DockStyle.Top, Height = S(178), Padding = P(20, 16, 20, 14), Margin = P(0, 0, 0, 14) };
            TableLayoutPanel sg = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 4 };
            sg.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, S(160)));
            sg.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            sg.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            sg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(40)));
            sg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(46)));
            sg.RowStyles.Add(new RowStyle(SizeType.Absolute, S(36)));

            Label lblHdr = Theme.CreateLabel("Startup && Behavior", Theme.FontCardTitle, Theme.TextPrimary);
            sg.SetColumnSpan(lblHdr, 2);
            sg.Controls.Add(lblHdr, 0, 0);

            _chkStartWithWindows = Theme.CreateCheck("Start Keystone with Windows (minimized to tray)");
            _chkStartWithWindows.Anchor = AnchorStyles.Left;
            _chkStartWithWindows.Checked = AppConfig.IsStartWithWindowsEnabled();
            _chkStartWithWindows.CheckedChanged += ChkStartWithWindows_CheckedChanged;
            sg.SetColumnSpan(_chkStartWithWindows, 2);
            sg.Controls.Add(_chkStartWithWindows, 0, 1);

            Label lblLaunch = Theme.CreateLabel("Apply on launch:", Theme.FontBody, Theme.TextSecondary);
            lblLaunch.Anchor = AnchorStyles.Left;
            sg.Controls.Add(lblLaunch, 0, 2);

            _cmbStartupPreset = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, FlatStyle = FlatStyle.Flat, BackColor = Theme.InputBg, ForeColor = Theme.TextPrimary, Dock = DockStyle.Fill, Margin = new Padding(0, 9, 0, 0) };
            _cmbStartupPreset.SelectedIndexChanged += CmbStartupPreset_SelectedIndexChanged;
            sg.Controls.Add(_cmbStartupPreset, 1, 2);

            _chkNotifications = Theme.CreateCheck("Show tray notifications when switching displays");
            _chkNotifications.Anchor = AnchorStyles.Left;
            _chkNotifications.Checked = _config.ShowNotifications;
            _chkNotifications.CheckedChanged += delegate { _config.ShowNotifications = _chkNotifications.Checked; SaveConfigQuietly(); };
            sg.SetColumnSpan(_chkNotifications, 2);
            sg.Controls.Add(_chkNotifications, 0, 3);

            cardStart.Controls.Add(sg);
            body.Controls.Add(cardStart, 0, 1);

            RoundedCardPanel cardInfo = new RoundedCardPanel { Dock = DockStyle.Top, Height = S(156), Padding = P(20, 16, 20, 14) };
            TableLayoutPanel ig = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 3 };
            ig.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            ig.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            ig.RowStyles.Add(new RowStyle(SizeType.AutoSize));

            ig.Controls.Add(Theme.CreateLabel("Config && Automation", Theme.FontCardTitle, Theme.TextPrimary), 0, 0);
            Label lblPath = Theme.CreateLabel("Config:  " + AppConfig.GetConfigPath() + "\nCLI flags:  --tray  --preset \"Name\"  --cycle  --toggle  --launch \"App\"  --awake  --awake-off  --hyper-toggle", Theme.FontSmall, Theme.TextSecondary);
            lblPath.Margin = new Padding(0, 10, 0, 14);
            ig.Controls.Add(lblPath, 0, 1);

            FlowLayoutPanel iflow = new FlowLayoutPanel { AutoSize = true };
            Button btnOpenCfg = Theme.CreateButton("Open Config Folder", false);
            btnOpenCfg.Margin = new Padding(0, 0, 8, 0);
            btnOpenCfg.Click += delegate { try { Process.Start("explorer.exe", "\"" + AppConfig.GetConfigDirectory() + "\""); } catch { } };
            Button btnOpenApp = Theme.CreateButton("Open App Folder", false);
            btnOpenApp.Click += delegate { try { Process.Start("explorer.exe", "\"" + System.IO.Path.GetDirectoryName(Application.ExecutablePath) + "\""); } catch { } };
            iflow.Controls.Add(btnOpenCfg);
            iflow.Controls.Add(btnOpenApp);
            ig.Controls.Add(iflow, 0, 2);

            cardInfo.Controls.Add(ig);
            body.Controls.Add(cardInfo, 0, 2);
            UpdateAwakeUi();
            return page;
        }

        private Button MakeAwakeBtn(string text, EventHandler onClick)
        {
            Button b = Theme.CreateButton(text, false);
            b.Height = S(31);
            b.Margin = P(0, 0, 8, 0);
            b.Click += onClick;
            return b;
        }

        private void ToggleAlwaysAwake()
        {
            if (_awakeEngine == null) return;
            if (_awakeEngine.IsActive) SetAwakeOff();
            else SetAwakeAlways();
        }

        private void SetAwakeOff()
        {
            if (_awakeEngine == null) return;
            _awakeEngine.SetOff(true);
            UpdateAwakeUi();
            RebuildTrayMenu();
            UpdateStatus("Keep Awake turned off — normal sleep restored.");
        }

        private void SetAwakeAlways()
        {
            if (_awakeEngine == null) return;
            _awakeEngine.SetIndefinite(true);
            UpdateAwakeUi();
            RebuildTrayMenu();
            UpdateStatus(_config.KeepAwakeKeepScreenOn ? "Always Awake ON (PC + screen)." : "Always Awake ON (PC only; screen may sleep).");
        }

        private void SetAwakeTimed(int minutes)
        {
            if (_awakeEngine == null) return;
            _awakeEngine.SetTimed(TimeSpan.FromMinutes(minutes));
            UpdateAwakeUi();
            RebuildTrayMenu();
            UpdateStatus("Keep Awake enabled for " + (minutes >= 60 ? (minutes / 60 + "h") : (minutes + "m")) + ".");
        }

        private void UpdateAwakeUi()
        {
            if (_awakeEngine == null) return;
            bool on = _awakeEngine.IsActive;
            string text = _awakeEngine.GetStatusText();
            Color fg = on ? Theme.Cyan : Theme.TextSecondary;
            Color bg = on ? Theme.AccentSoft : Theme.CardBg;
            Color border = on ? Theme.Accent : Theme.BorderStrong;

            if (_sideAwakePill != null)
            {
                _sideAwakePill.Text = on ? ("\u2615 " + text) : "Awake: Off";
                _sideAwakePill.ForeColor = fg;
                _sideAwakePill.FillColor = bg;
                _sideAwakePill.StrokeColor = border;
                _sideAwakePill.Invalidate();
            }
            if (_pillAwakeStatus != null)
            {
                _pillAwakeStatus.Text = text;
                _pillAwakeStatus.ForeColor = fg;
                _pillAwakeStatus.FillColor = bg;
                _pillAwakeStatus.StrokeColor = border;
                _pillAwakeStatus.Width = Math.Min(240, Math.Max(110, TextRenderer.MeasureText(text, Theme.FontPill).Width + 24));
                _pillAwakeStatus.Invalidate();
            }
            if (_btnAwakeOff != null && _btnAwakeAlways != null)
            {
                _btnAwakeOff.BackColor = (_awakeEngine.Mode == KeepAwakeMode.Off) ? Theme.Accent : Theme.CardHover;
                _btnAwakeOff.ForeColor = (_awakeEngine.Mode == KeepAwakeMode.Off) ? Color.White : Theme.TextPrimary;
                _btnAwakeAlways.BackColor = (_awakeEngine.Mode == KeepAwakeMode.Indefinite) ? Theme.Accent : Theme.CardHover;
                _btnAwakeAlways.ForeColor = (_awakeEngine.Mode == KeepAwakeMode.Indefinite) ? Color.White : Theme.TextPrimary;
            }
        }

        private ListView CreateDarkListView()
        {
            ListView lv = new ListView();
            lv.Dock = DockStyle.Fill;
            lv.View = View.Details;
            lv.FullRowSelect = true;
            lv.MultiSelect = false;
            lv.BorderStyle = BorderStyle.None;
            lv.BackColor = Theme.InputBg;
            lv.ForeColor = Theme.TextPrimary;
            lv.HeaderStyle = ColumnHeaderStyle.Nonclickable;
            lv.OwnerDraw = true;
            lv.DrawColumnHeader += DarkList_DrawHeader;
            lv.DrawItem += delegate { };
            lv.DrawSubItem += DarkList_DrawSubItem;
            return lv;
        }

        private void DarkList_DrawHeader(object sender, DrawListViewColumnHeaderEventArgs e)
        {
            using (SolidBrush b = new SolidBrush(Theme.SidebarBg)) e.Graphics.FillRectangle(b, e.Bounds);
            using (Pen p = new Pen(Theme.Border)) e.Graphics.DrawLine(p, e.Bounds.Left, e.Bounds.Bottom - 1, e.Bounds.Right, e.Bounds.Bottom - 1);
            Rectangle r = new Rectangle(e.Bounds.X + 10, e.Bounds.Y, e.Bounds.Width - 14, e.Bounds.Height);
            TextRenderer.DrawText(e.Graphics, e.Header.Text, Theme.FontSmall, r, Theme.TextSecondary, TextFormatFlags.VerticalCenter | TextFormatFlags.Left);
        }

        private void DarkList_DrawSubItem(object sender, DrawListViewSubItemEventArgs e)
        {
            ListView lv = sender as ListView;
            bool sel = e.Item.Selected;
            Color bg = sel ? Theme.AccentSoft : (e.ItemIndex % 2 == 0 ? Theme.InputBg : Color.FromArgb(20, 24, 34));
            using (SolidBrush b = new SolidBrush(bg)) e.Graphics.FillRectangle(b, e.Bounds);

            int textX = e.Bounds.X + 10;
            if (lv != null && lv.CheckBoxes && e.ColumnIndex == 0)
            {
                Rectangle box = new Rectangle(e.Bounds.X + 10, e.Bounds.Y + (e.Bounds.Height - 14) / 2, 14, 14);
                using (SolidBrush fb = new SolidBrush(e.Item.Checked ? Theme.Accent : Theme.CardBg))
                    e.Graphics.FillRectangle(fb, box);
                using (Pen pen = new Pen(e.Item.Checked ? Theme.Accent : Theme.BorderStrong))
                    e.Graphics.DrawRectangle(pen, box);
                if (e.Item.Checked)
                {
                    using (Pen ck = new Pen(Color.White, 1.8f))
                    {
                        e.Graphics.DrawLine(ck, box.X + 3, box.Y + 7, box.X + 6, box.Y + 10);
                        e.Graphics.DrawLine(ck, box.X + 6, box.Y + 10, box.X + 11, box.Y + 4);
                    }
                }
                textX = e.Bounds.X + 32;
            }

            Color fg = e.ColumnIndex == 0 ? Theme.TextPrimary : e.Item.ForeColor;
            if (fg == Color.Empty || fg == SystemColors.WindowText) fg = Theme.TextSecondary;
            Font f = e.ColumnIndex == 0 ? Theme.FontBodyBold : Theme.FontSmall;
            Rectangle tr = new Rectangle(textX, e.Bounds.Y, Math.Max(10, e.Bounds.Right - textX - 8), e.Bounds.Height);
            TextRenderer.DrawText(e.Graphics, e.SubItem.Text, f, tr, fg, TextFormatFlags.VerticalCenter | TextFormatFlags.Left | TextFormatFlags.EndEllipsis);
        }

        private void ResizePresetColumns()
        {
            if (_presetList == null || _presetList.Columns.Count < 4) return;
            int w = _presetList.ClientSize.Width - SystemInformation.VerticalScrollBarWidth - 2;
            if (w < 300) w = _presetList.ClientSize.Width - 6;
            int c0 = Math.Max(S(110), (int)(w * 0.25));
            int c2 = S(60);
            int c3 = S(115);
            int c1 = Math.Max(S(120), w - c0 - c2 - c3);
            _presetList.Columns[0].Width = c0;
            _presetList.Columns[1].Width = c1;
            _presetList.Columns[2].Width = c2;
            _presetList.Columns[3].Width = c3;
        }

        private void ResizeMonitorColumns()
        {
            if (_monitorList == null || _monitorList.Columns.Count < 3) return;
            int w = _monitorList.ClientSize.Width - SystemInformation.VerticalScrollBarWidth - 2;
            if (w < 300) w = _monitorList.ClientSize.Width - 6;
            int c2 = S(90);
            int c0 = Math.Max(S(180), (int)(w * 0.45));
            int c1 = Math.Max(S(140), w - c0 - c2);
            _monitorList.Columns[0].Width = c0;
            _monitorList.Columns[1].Width = c1;
            _monitorList.Columns[2].Width = c2;
        }

        // ==================== TRAY ====================
        private void InitializeTray()
        {
            _trayMenu = new ContextMenuStrip();
            _trayMenu.Renderer = Theme.CreateDarkMenuRenderer();
            _trayMenu.BackColor = Theme.CardBg;
            _trayMenu.ForeColor = Theme.TextPrimary;
            _trayMenu.ShowImageMargin = true;

            _trayIcon = new NotifyIcon();
            _trayIcon.Icon = _iconActive;
            _trayIcon.Text = "Keystone";
            _trayIcon.ContextMenuStrip = _trayMenu;
            _trayIcon.Visible = true;
            _trayIcon.DoubleClick += delegate { ShowSettingsWindow(); };
            _trayIcon.MouseClick += delegate(object s, MouseEventArgs e) { if (e.Button == MouseButtons.Right) RebuildTrayMenu(); };
            RebuildTrayMenu();
        }

        private ToolStripMenuItem MakeTrayItem(string text, EventHandler onClick)
        {
            ToolStripMenuItem mi = new ToolStripMenuItem(text);
            mi.ForeColor = Theme.TextPrimary;
            if (onClick != null) mi.Click += onClick;
            return mi;
        }

        private void RebuildTrayMenu()
        {
            _trayMenu.Items.Clear();

            ToolStripMenuItem hyperItem = MakeTrayItem("Hyper Key  (" + _config.FormatHyperChord() + ")", delegate
            {
                _config.HyperKeyEnabled = !_config.HyperKeyEnabled;
                _suppressHyperUi = true;
                if (_chkHyperEnabled != null) _chkHyperEnabled.Checked = _config.HyperKeyEnabled;
                _suppressHyperUi = false;
                SaveConfigQuietly();
                if (_hyperEngine != null) _hyperEngine.SyncWithConfig();
                UpdateHyperStatusUi();
                RebuildTrayMenu();
            });
            hyperItem.Checked = _config.HyperKeyEnabled;
            hyperItem.Font = Theme.FontBodyBold;
            _trayMenu.Items.Add(hyperItem);

            ToolStripMenuItem fsItem = MakeTrayItem("Pause Hyper in Fullscreen", delegate
            {
                _config.HyperKeyPauseInFullscreen = !_config.HyperKeyPauseInFullscreen;
                _suppressHyperUi = true;
                if (_chkHyperFullscreen != null) _chkHyperFullscreen.Checked = _config.HyperKeyPauseInFullscreen;
                _suppressHyperUi = false;
                SaveConfigQuietly();
                UpdateHyperStatusUi();
                RebuildTrayMenu();
            });
            fsItem.Checked = _config.HyperKeyPauseInFullscreen;
            _trayMenu.Items.Add(fsItem);

            _trayMenu.Items.Add(new ToolStripSeparator());

            ToolStripMenuItem awakeRoot = MakeTrayItem(_awakeEngine != null && _awakeEngine.IsActive ? _awakeEngine.GetStatusText() : "Keep Awake", null);
            awakeRoot.Font = Theme.FontBodyBold;
            ToolStripMenuItem aOff = MakeTrayItem("Off", delegate { SetAwakeOff(); });
            aOff.Checked = (_awakeEngine == null || _awakeEngine.Mode == KeepAwakeMode.Off);
            ToolStripMenuItem aAlways = MakeTrayItem("Always Awake", delegate { SetAwakeAlways(); });
            aAlways.Checked = (_awakeEngine != null && _awakeEngine.Mode == KeepAwakeMode.Indefinite);
            ToolStripMenuItem a30 = MakeTrayItem("30 minutes", delegate { SetAwakeTimed(30); });
            ToolStripMenuItem a60 = MakeTrayItem("1 hour", delegate { SetAwakeTimed(60); });
            ToolStripMenuItem a120 = MakeTrayItem("2 hours", delegate { SetAwakeTimed(120); });
            ToolStripMenuItem a240 = MakeTrayItem("4 hours", delegate { SetAwakeTimed(240); });
            ToolStripMenuItem aScreen = MakeTrayItem("Keep screen on too", delegate
            {
                _config.KeepAwakeKeepScreenOn = !_config.KeepAwakeKeepScreenOn;
                if (_chkAwakeScreenOn != null) _chkAwakeScreenOn.Checked = _config.KeepAwakeKeepScreenOn;
                SaveConfigQuietly();
                if (_awakeEngine != null) _awakeEngine.Reapply();
                UpdateAwakeUi();
                RebuildTrayMenu();
            });
            aScreen.Checked = _config.KeepAwakeKeepScreenOn;
            awakeRoot.DropDownItems.AddRange(new ToolStripItem[] { aOff, aAlways, new ToolStripSeparator(), a30, a60, a120, a240, new ToolStripSeparator(), aScreen });
            _trayMenu.Items.Add(awakeRoot);

            _trayMenu.Items.Add(new ToolStripSeparator());

            if (_config.Presets != null && _config.Presets.Count > 0)
            {
                List<DisplayPreset> cycle = _config.GetCyclePresets();
                if (cycle.Count > 0)
                {
                    ToolStripMenuItem cycleItem = MakeTrayItem("Cycle Next Preset", delegate { ExecuteCyclePreset(); });
                    if (_config.CycleHotkeyVirtualKey != 0)
                        cycleItem.ShortcutKeyDisplayString = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);
                    _trayMenu.Items.Add(cycleItem);
                }
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    DisplayPreset captured = p;
                    ToolStripMenuItem pi = MakeTrayItem("Preset: " + p.Name, delegate { ExecuteApplyPreset(captured); });
                    pi.Checked = string.Equals(_config.LastAppliedPresetId, p.Id, StringComparison.OrdinalIgnoreCase);
                    if (p.HotkeyVirtualKey != 0) pi.ShortcutKeyDisplayString = AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey);
                    _trayMenu.Items.Add(pi);
                }
                _trayMenu.Items.Add(new ToolStripSeparator());
            }

            ToolStripMenuItem toggleItem = MakeTrayItem("Toggle Checked Display(s)", delegate { ExecuteToggleSelected(); });
            if (_config.HotkeyVirtualKey != 0) toggleItem.ShortcutKeyDisplayString = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);
            toggleItem.Enabled = _config.SelectedMonitorIds.Count > 0;
            _trayMenu.Items.Add(toggleItem);

            for (int i = 0; i < _currentMonitors.Count; i++)
            {
                MonitorInfo mi = _currentMonitors[i];
                string lbl = !mi.IsConnected ? (mi.FriendlyName + "  (Offline)")
                    : (mi.IsActive ? ("Turn OFF: " + mi.FriendlyName + (mi.IsPrimary ? " (Primary)" : "")) : ("Turn ON: " + mi.FriendlyName));
                string id = mi.StableId;
                bool target = !mi.IsActive;
                ToolStripMenuItem dItem = MakeTrayItem(lbl, delegate { ExecuteEnableList(new string[] { id }, target); });
                dItem.Enabled = mi.IsConnected;
                _trayMenu.Items.Add(dItem);
            }

            _trayMenu.Items.Add(new ToolStripSeparator());

            if (_config.AppShortcuts != null && _config.AppShortcuts.Count > 0)
            {
                ToolStripMenuItem appsRoot = MakeTrayItem("Launch Apps", null);
                for (int i = 0; i < _config.AppShortcuts.Count; i++)
                {
                    AppShortcut a = _config.AppShortcuts[i];
                    AppShortcut captured = a;
                    ToolStripMenuItem ai = MakeTrayItem(a.Name, delegate { RunAppShortcutWithFeedback(captured); });
                    if (a.HotkeyVirtualKey != 0) ai.ShortcutKeyDisplayString = AppConfig.FormatHotkey(a.HotkeyModifiers, a.HotkeyVirtualKey);
                    appsRoot.DropDownItems.Add(ai);
                }
                _trayMenu.Items.Add(appsRoot);
                _trayMenu.Items.Add(new ToolStripSeparator());
            }

            _trayMenu.Items.Add(MakeTrayItem("Open Keystone...", delegate { ShowSettingsWindow(); }));
            _trayMenu.Items.Add(MakeTrayItem("Quit", delegate { QuitApp(); }));
        }

        // ==================== LIFECYCLE ====================
        private void MainForm_Load(object sender, EventArgs e)
        {
            Theme.ApplyDarkTitleBar(this);
            Theme.ApplyDarkScrollbars(_lstHyperExclusions);
            Theme.ApplyDarkScrollbars(_presetList);
            Theme.ApplyDarkScrollbars(_monitorList);
            Theme.ApplyDarkScrollbars(_appList);
            Theme.SetPlaceholder(_txtManualExe, "e.g. cs2.exe or game executable...");
            RefreshMonitors(true);
            RefreshPresetsList();
            RefreshStartupPresetDropdown();
            RegisterAllHotkeys(false);
            if (_hyperEngine != null) _hyperEngine.SyncWithConfig();
            UpdateHyperStatusUi();
            UpdateAwakeUi();
            _liveStatusTimer.Start();

            if (_startMinimized)
            {
                BeginInvoke(new Action(delegate { Hide(); ShowInTaskbar = false; }));
            }

            bool hasStartupPreset = !string.IsNullOrEmpty(_config.StartupPresetId) && _config.FindPresetById(_config.StartupPresetId) != null;
            if (hasStartupPreset || (_config.DisconnectSelectedOnLaunch && _config.SelectedMonitorIds.Count > 0))
            {
                _startupActionTimer.Start();
            }
        }

        private void MainForm_ResizeEnd(object sender, EventArgs e)
        {
            if (WindowState == FormWindowState.Normal && Width >= MinimumSize.Width && Height >= MinimumSize.Height)
            {
                _config.WindowWidth = Width;
                _config.WindowHeight = Height;
                SaveConfigQuietly();
            }
        }

        private void MainForm_FormClosing(object sender, FormClosingEventArgs e)
        {
            if (!_allowClose && e.CloseReason == CloseReason.UserClosing)
            {
                e.Cancel = true;
                HideToTray();
                return;
            }
            if (_liveStatusTimer != null) { _liveStatusTimer.Stop(); _liveStatusTimer.Dispose(); _liveStatusTimer = null; }
            if (_displayRefreshTimer != null) { _displayRefreshTimer.Stop(); _displayRefreshTimer.Dispose(); _displayRefreshTimer = null; }
            if (_startupActionTimer != null) { _startupActionTimer.Stop(); _startupActionTimer.Dispose(); _startupActionTimer = null; }
            if (_hyperEngine != null) { _hyperEngine.Dispose(); _hyperEngine = null; }
            if (_awakeEngine != null) { _awakeEngine.Dispose(); _awakeEngine = null; }
            UnregisterAllHotkeys();
            if (_trayIcon != null) { _trayIcon.Visible = false; _trayIcon.Dispose(); _trayIcon = null; }
            if (_iconActive != null) { _iconActive.Dispose(); _iconActive = null; }
            if (_iconPaused != null) { _iconPaused.Dispose(); _iconPaused = null; }
        }

        private void HideToTray()
        {
            if (_recordTarget != RecordTarget.None) StopRecording(false);
            Hide();
            ShowInTaskbar = false;
            if (!_config.HasShownTrayHint)
            {
                _config.HasShownTrayHint = true;
                SaveConfigQuietly();
                ShowBalloon(ToolTipIcon.Info, "Keystone is running", "Displays, presets & Hyper Key stay active in your system tray.");
            }
        }

        public void ShowSettingsWindow()
        {
            RefreshMonitors(true);
            RefreshPresetsList();
            RefreshStartupPresetDropdown();
            RefreshHyperExclusionsList();
            ShowInTaskbar = true;
            Show();
            if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
            Theme.ApplyDarkTitleBar(this);
            Activate();
            BringToFront();
        }

        private void QuitApp() { _allowClose = true; Close(); Application.Exit(); }

        // ==================== DISPLAY & PRESET LOGIC ====================
        private void RunStartupActionIfConfigured()
        {
            if (_didStartupAction) return;
            _didStartupAction = true;
            if (!string.IsNullOrEmpty(_config.StartupPresetId))
            {
                if (_config.StartupPresetId == "__DISCONNECT_CHECKED__") { RunLegacyStartupDisconnect(); return; }
                DisplayPreset preset = _config.FindPresetById(_config.StartupPresetId);
                if (preset != null) { ExecuteApplyPreset(preset); return; }
            }
            if (_config.DisconnectSelectedOnLaunch) RunLegacyStartupDisconnect();
        }

        private void RunLegacyStartupDisconnect()
        {
            List<MonitorInfo> mons = DisplayManager.GetMonitors(_config, true);
            int activeCount = 0;
            List<string> toDisable = new List<string>();
            for (int i = 0; i < mons.Count; i++)
            {
                if (mons[i].IsActive) { activeCount++; if (_config.IsSelected(mons[i].StableId)) toDisable.Add(mons[i].StableId); }
            }
            if (toDisable.Count == 0 || activeCount - toDisable.Count < 1) return;
            DisplayActionResult res = DisplayManager.SetMonitorsEnabled(_config, toDisable, false);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void RefreshMonitors(bool updateSavedProfiles)
        {
            _currentMonitors = DisplayManager.GetMonitors(_config, updateSavedProfiles);
            string prevId = GetHighlightedMonitorId();
            _suppressChecks = true;
            _monitorList.BeginUpdate();
            _monitorList.Items.Clear();

            for (int i = 0; i < _currentMonitors.Count; i++)
            {
                MonitorInfo mi = _currentMonitors[i];
                ListViewItem item = new ListViewItem(mi.FriendlyName) { Tag = mi };
                string portRes = mi.ConnectionType + (mi.Width > 0 && mi.Height > 0 ? (" \u00B7 " + mi.Width + "\u00D7" + mi.Height) : "");
                item.SubItems.Add(portRes);
                if (!mi.IsConnected) { item.SubItems.Add("Offline"); item.ForeColor = Theme.TextMuted; }
                else if (mi.IsActive) { item.SubItems.Add(mi.IsPrimary ? "Primary" : "ON"); item.ForeColor = Theme.Green; }
                else { item.SubItems.Add("OFF"); item.ForeColor = Theme.Amber; }
                item.Checked = _config.IsSelected(mi.StableId);
                if (prevId != null && string.Equals(mi.StableId, prevId, StringComparison.OrdinalIgnoreCase)) item.Selected = true;
                _monitorList.Items.Add(item);
            }
            _monitorList.EndUpdate();
            _suppressChecks = false;

            ResizeMonitorColumns();
            UpdateMonitorActionButtons();
            RefreshPresetsList();
            RebuildTrayMenu();
            UpdateDefaultStatusText();
        }

        private void RefreshPresetsList()
        {
            if (_presetList == null) return;
            string prevId = GetSelectedPresetId();
            _presetList.BeginUpdate();
            _presetList.Items.Clear();
            if (_config.Presets != null)
            {
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    ListViewItem item = new ListViewItem(p.Name) { Tag = p };
                    item.SubItems.Add(DisplayManager.BuildPresetSummary(_config, p));
                    item.SubItems.Add(p.IncludeInCycle ? "Yes" : "No");
                    item.SubItems.Add(p.HotkeyVirtualKey != 0 ? AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey) : "\u2014");
                    item.ForeColor = string.Equals(_config.LastAppliedPresetId, p.Id, StringComparison.OrdinalIgnoreCase) ? Theme.Cyan : Theme.TextSecondary;
                    if (prevId != null && string.Equals(p.Id, prevId, StringComparison.OrdinalIgnoreCase)) item.Selected = true;
                    _presetList.Items.Add(item);
                }
            }
            _presetList.EndUpdate();
            ResizePresetColumns();
            UpdatePresetButtons();
        }

        private void RefreshStartupPresetDropdown()
        {
            if (_cmbStartupPreset == null) return;
            _suppressStartupCombo = true;
            _cmbStartupPreset.Items.Clear();
            _cmbStartupPreset.Items.Add(new StartupPresetItem("", "(Do nothing on launch)"));
            _cmbStartupPreset.Items.Add(new StartupPresetItem("__DISCONNECT_CHECKED__", "Disconnect checked display(s)"));
            int sel = (_config.DisconnectSelectedOnLaunch || _config.StartupPresetId == "__DISCONNECT_CHECKED__") ? 1 : 0;
            if (_config.Presets != null)
            {
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    int idx = _cmbStartupPreset.Items.Add(new StartupPresetItem(p.Id, "Apply preset: " + p.Name));
                    if (string.Equals(_config.StartupPresetId, p.Id, StringComparison.OrdinalIgnoreCase)) sel = idx;
                }
            }
            _cmbStartupPreset.SelectedIndex = sel;
            _suppressStartupCombo = false;
        }

        private void CmbStartupPreset_SelectedIndexChanged(object sender, EventArgs e)
        {
            if (_suppressStartupCombo) return;
            StartupPresetItem item = _cmbStartupPreset.SelectedItem as StartupPresetItem;
            if (item == null) return;
            if (item.Id == "__DISCONNECT_CHECKED__") { _config.StartupPresetId = "__DISCONNECT_CHECKED__"; _config.DisconnectSelectedOnLaunch = true; }
            else { _config.StartupPresetId = item.Id; _config.DisconnectSelectedOnLaunch = false; }
            SaveConfigQuietly();
            UpdateStatus("Launch action updated.");
        }

        private DisplayPreset GetSelectedPreset() { return (_presetList != null && _presetList.SelectedItems.Count > 0) ? _presetList.SelectedItems[0].Tag as DisplayPreset : null; }
        private string GetSelectedPresetId() { DisplayPreset p = GetSelectedPreset(); return p != null ? p.Id : null; }
        private void UpdatePresetButtons()
        {
            bool h = GetSelectedPreset() != null;
            _btnApplyPreset.Enabled = h; _btnEditPreset.Enabled = h; _btnDeletePreset.Enabled = h;
        }

        private void BtnSaveCurrentPreset_Click(object sender, EventArgs e)
        {
            string name = (_config.Presets.Count == 0) ? "Monitor Mode" : ("Setup " + (_config.Presets.Count + 1));
            OpenPresetEditor(DisplayManager.CapturePresetFromCurrent(_config, name));
        }

        private void OpenPresetEditor(DisplayPreset preset)
        {
            UnregisterAllHotkeys();
            try
            {
                using (PresetEditorForm dlg = new PresetEditorForm(_config, _currentMonitors, preset))
                {
                    if (dlg.ShowDialog(this) == DialogResult.OK && dlg.ResultPreset != null)
                    {
                        _config.UpsertPreset(dlg.ResultPreset);
                        SaveConfigQuietly();
                        RefreshPresetsList();
                        RefreshStartupPresetDropdown();
                        RebuildTrayMenu();
                        UpdateStatus("Saved preset: " + dlg.ResultPreset.Name);
                    }
                }
            }
            finally { RegisterAllHotkeys(true); }
        }

        private void BtnDeletePreset_Click(object sender, EventArgs e)
        {
            DisplayPreset sel = GetSelectedPreset();
            if (sel == null) return;
            if (MessageBox.Show(this, "Delete preset '" + sel.Name + "'?", "Confirm Delete", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            _config.DeletePreset(sel.Id);
            SaveConfigQuietly();
            RefreshPresetsList();
            RefreshStartupPresetDropdown();
            RegisterAllHotkeys(false);
            RebuildTrayMenu();
            UpdateStatus("Deleted preset: " + sel.Name);
        }

        private void BtnRename_Click(object sender, EventArgs e)
        {
            MonitorInfo sel = GetHighlightedMonitor();
            if (sel == null) return;
            string input = ShowSimpleInputDialog("Rename Display", "Friendly label for " + (string.IsNullOrEmpty(sel.HardwareName) ? sel.FriendlyName : sel.HardwareName) + " (blank resets):", sel.FriendlyName);
            if (input == null) return;
            _config.SetCustomLabel(sel.StableId, sel.HardwareName, input);
            SaveConfigQuietly();
            RefreshMonitors(false);
            UpdateStatus(string.IsNullOrEmpty(input.Trim()) ? "Reset display name." : ("Renamed display to: " + input.Trim()));
        }

        private string ShowSimpleInputDialog(string title, string prompt, string defaultValue)
        {
            using (Form dlg = new Form())
            {
                dlg.Text = title;
                dlg.Font = Theme.FontBody;
                dlg.BackColor = Theme.WindowBg;
                dlg.ForeColor = Theme.TextPrimary;
                dlg.FormBorderStyle = FormBorderStyle.FixedDialog;
                dlg.MaximizeBox = false;
                dlg.MinimizeBox = false;
                dlg.StartPosition = FormStartPosition.CenterParent;
                dlg.ClientSize = new Size(380, 152);
                dlg.Load += delegate { Theme.ApplyDarkTitleBar(dlg); };

                Label lbl = Theme.CreateLabel(prompt, Theme.FontSmall, Theme.TextSecondary);
                lbl.AutoSize = false; lbl.Location = new Point(18, 16); lbl.Size = new Size(344, 34);
                dlg.Controls.Add(lbl);

                RoundedCardPanel tw = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 7f, Location = new Point(18, 56), Size = new Size(344, 32), Padding = new Padding(10, 6, 10, 6) };
                TextBox txt = new TextBox { Text = defaultValue ?? "", Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, BackColor = Theme.InputBg, ForeColor = Theme.TextPrimary, Font = Theme.FontBody };
                tw.Controls.Add(txt);
                dlg.Controls.Add(tw);

                Button btnCancel = Theme.CreateButton("Cancel", false);
                btnCancel.Location = new Point(206, 104); btnCancel.DialogResult = DialogResult.Cancel;
                dlg.Controls.Add(btnCancel);

                Button btnOk = Theme.CreateButton("Save", true);
                btnOk.Location = new Point(288, 104); btnOk.DialogResult = DialogResult.OK;
                dlg.Controls.Add(btnOk);

                dlg.AcceptButton = btnOk; dlg.CancelButton = btnCancel;
                return dlg.ShowDialog(this) == DialogResult.OK ? txt.Text : null;
            }
        }

        private void MonitorList_ItemChecked(object sender, ItemCheckedEventArgs e)
        {
            if (_suppressChecks) return;
            MonitorInfo mi = e.Item.Tag as MonitorInfo;
            if (mi == null) return;
            _config.SetSelected(mi.StableId, e.Item.Checked);
            SaveConfigQuietly();
            UpdateMonitorActionButtons();
            RebuildTrayMenu();
        }

        private MonitorInfo GetHighlightedMonitor() { return (_monitorList != null && _monitorList.SelectedItems.Count > 0) ? _monitorList.SelectedItems[0].Tag as MonitorInfo : null; }
        private string GetHighlightedMonitorId() { MonitorInfo m = GetHighlightedMonitor(); return m != null ? m.StableId : null; }
        private void UpdateMonitorActionButtons()
        {
            MonitorInfo sel = GetHighlightedMonitor();
            bool hasChecked = _config.SelectedMonitorIds.Count > 0;
            _btnToggleSelected.Enabled = hasChecked;
            _btnTurnOn.Enabled = (sel != null && sel.IsConnected && !sel.IsActive) || (sel == null && hasChecked);
            _btnTurnOff.Enabled = (sel != null && sel.IsConnected && sel.IsActive) || (sel == null && hasChecked);
            _btnRename.Enabled = sel != null;
            _btnForget.Enabled = sel != null && !sel.IsConnected;
        }

        private void BtnForget_Click(object sender, EventArgs e)
        {
            MonitorInfo sel = GetHighlightedMonitor();
            if (sel == null || sel.IsConnected) return;
            _config.ForgetMonitor(sel.StableId);
            SaveConfigQuietly();
            RefreshMonitors(false);
            UpdateStatus("Removed offline monitor: " + sel.FriendlyName);
        }

        private void ExecuteApplySelectedPreset() { DisplayPreset p = GetSelectedPreset(); if (p != null) ExecuteApplyPreset(p); }
        private void ExecuteApplyPreset(DisplayPreset p) { DisplayActionResult r = DisplayManager.ApplyPreset(_config, p); RefreshMonitors(false); NotifyActionResult(r); }
        private void ExecuteCyclePreset() { DisplayActionResult r = DisplayManager.CyclePreset(_config); RefreshMonitors(false); NotifyActionResult(r); }
        private void ExecuteToggleSelected() { DisplayActionResult r = DisplayManager.ToggleMonitors(_config, _config.SelectedMonitorIds); RefreshMonitors(false); NotifyActionResult(r); }
        private void ExecuteSingleAction(bool on)
        {
            MonitorInfo sel = GetHighlightedMonitor();
            ExecuteEnableList(sel != null ? (IList<string>)new string[] { sel.StableId } : _config.SelectedMonitorIds, on);
        }
        private void ExecuteEnableList(IList<string> ids, bool on) { DisplayActionResult r = DisplayManager.SetMonitorsEnabled(_config, ids, on); RefreshMonitors(false); NotifyActionResult(r); }
        private void NotifyActionResult(DisplayActionResult r)
        {
            UpdateStatus(r.Message);
            if (_config.ShowNotifications) ShowBalloon(r.Success ? ToolTipIcon.Info : ToolTipIcon.Warning, "Keystone", r.Message);
        }

        // ==================== HOTKEYS ====================
        private void StartRecording(RecordTarget t)
        {
            _recordTarget = t;
            UnregisterAllHotkeys();
            if (t == RecordTarget.Cycle) { _btnSetCycleHotkey.Text = "Esc"; _lblCycleHotkeyValue.Text = "Press key..."; }
            else if (t == RecordTarget.QuickToggle) { _btnSetQuickHotkey.Text = "Esc"; _lblQuickHotkeyValue.Text = "Press key..."; }
            Focus();
        }

        private void StopRecording(bool feedback)
        {
            _recordTarget = RecordTarget.None;
            _btnSetCycleHotkey.Text = "Set";
            _lblCycleHotkeyValue.Text = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);
            _btnSetQuickHotkey.Text = "Set";
            _lblQuickHotkeyValue.Text = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);
            RegisterAllHotkeys(feedback);
        }

        private void ClearHotkey(RecordTarget t)
        {
            if (t == RecordTarget.Cycle) { _config.CycleHotkeyModifiers = 0; _config.CycleHotkeyVirtualKey = 0; }
            else { _config.HotkeyModifiers = 0; _config.HotkeyVirtualKey = 0; }
            SaveConfigQuietly(); StopRecording(false); RebuildTrayMenu(); UpdateStatus("Shortcut cleared.");
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (_recordTarget != RecordTarget.None)
            {
                Keys kc = keyData & Keys.KeyCode;
                if (kc == Keys.Escape) { StopRecording(false); UpdateStatus("Shortcut recording cancelled."); return true; }
                Label targetLbl = (_recordTarget == RecordTarget.Cycle) ? _lblCycleHotkeyValue : _lblQuickHotkeyValue;
                if (AppConfig.IsModifierKey(kc)) { targetLbl.Text = AppConfig.FormatHotkey(AppConfig.ReadCurrentModifiers(keyData), 0).Replace("Not set", "..."); return true; }
                uint mods = AppConfig.ReadCurrentModifiers(keyData);
                if (AppConfig.IsPlainTypingKey(mods, kc))
                {
                    if (MessageBox.Show(this, "Bind '" + AppConfig.FormatVirtualKey(kc) + "' alone? It will intercept typing.", "Confirm Single Key", MessageBoxButtons.YesNo, MessageBoxIcon.Warning) != DialogResult.Yes)
                    { targetLbl.Text = "Press a key..."; return true; }
                }
                SaveRecordedKey(mods, (uint)kc);
                return true;
            }
            return base.ProcessCmdKey(ref msg, keyData);
        }

        private void MainForm_KeyUp(object sender, KeyEventArgs e)
        {
            if (_recordTarget != RecordTarget.None && e.KeyCode == Keys.PrintScreen)
            {
                SaveRecordedKey(AppConfig.ReadCurrentModifiers(e.KeyData), (uint)Keys.PrintScreen);
                e.Handled = true;
            }
        }

        private void SaveRecordedKey(uint mods, uint vk)
        {
            if (_recordTarget == RecordTarget.Cycle) { _config.CycleHotkeyModifiers = mods; _config.CycleHotkeyVirtualKey = vk; }
            else { _config.HotkeyModifiers = mods; _config.HotkeyVirtualKey = vk; }
            SaveConfigQuietly(); StopRecording(true); RebuildTrayMenu();
        }

        private void RegisterAllHotkeys(bool showPopup)
        {
            UnregisterAllHotkeys();
            if (!IsHandleCreated) return;
            List<string> fail = new List<string>();
            if (_config.CycleHotkeyVirtualKey != 0 && !TryRegister(HOTKEY_CYCLE_ID, _config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey))
                fail.Add("Cycle (" + AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey) + ")");
            if (_config.HotkeyVirtualKey != 0 && !TryRegister(HOTKEY_QUICK_TOGGLE_ID, _config.HotkeyModifiers, _config.HotkeyVirtualKey))
                fail.Add("Quick Toggle (" + AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey) + ")");
            if (_config.Presets != null)
            {
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    if (p.HotkeyVirtualKey == 0) continue;
                    int id = HOTKEY_PRESET_BASE_ID + i;
                    if (TryRegister(id, p.HotkeyModifiers, p.HotkeyVirtualKey)) _hotkeyIdToPresetId[id] = p.Id;
                    else fail.Add(p.Name);
                }
            }
            if (_config.AppShortcuts != null)
            {
                for (int i = 0; i < _config.AppShortcuts.Count; i++)
                {
                    AppShortcut a = _config.AppShortcuts[i];
                    if (a.HotkeyVirtualKey == 0) continue;
                    int id = HOTKEY_APP_BASE_ID + i;
                    if (TryRegister(id, a.HotkeyModifiers, a.HotkeyVirtualKey)) _hotkeyIdToAppId[id] = a.Id;
                    else fail.Add(a.Name + " (" + AppConfig.FormatHotkey(a.HotkeyModifiers, a.HotkeyVirtualKey) + ")");
                }
            }
            if (fail.Count > 0)
            {
                string m = "Shortcut unavailable: " + string.Join(", ", fail.ToArray());
                UpdateStatus(m);
                if (showPopup) MessageBox.Show(this, m, "Shortcut Unavailable", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            }
            else UpdateDefaultStatusText();
        }

        private bool TryRegister(int id, uint mods, uint vk) { bool ok = RegisterHotKey(Handle, id, mods | MOD_NOREPEAT, vk); if (ok) _registeredHotkeyIds.Add(id); return ok; }
        private void UnregisterAllHotkeys()
        {
            if (IsHandleCreated) for (int i = 0; i < _registeredHotkeyIds.Count; i++) UnregisterHotKey(Handle, _registeredHotkeyIds[i]);
            _registeredHotkeyIds.Clear(); _hotkeyIdToPresetId.Clear(); _hotkeyIdToAppId.Clear();
        }

        private void ChkStartWithWindows_CheckedChanged(object sender, EventArgs e)
        {
            bool ok = AppConfig.SetStartWithWindows(_chkStartWithWindows.Checked, Application.ExecutablePath);
            UpdateStatus(ok ? (_chkStartWithWindows.Checked ? "Added Keystone to Windows startup." : "Removed Keystone from Windows startup.") : "Could not update Windows startup entry.");
        }

        private void UpdateDefaultStatusText()
        {
            int hc = _registeredHotkeyIds.Count;
            int pc = _config.Presets != null ? _config.Presets.Count : 0;
            int ec = _config.HyperKeyExcludedApps != null ? _config.HyperKeyExcludedApps.Count : 0;
            int ac = _config.AppShortcuts != null ? _config.AppShortcuts.Count : 0;
            UpdateStatus("Ready  \u00B7  Hyper: " + (_config.HyperKeyEnabled ? _config.FormatHyperChord() : "Off") + " (" + ec + " excl.)  \u00B7  " + pc + " preset" + (pc == 1 ? "" : "s") + "  \u00B7  " + ac + " app" + (ac == 1 ? "" : "s") + "  \u00B7  " + hc + " hotkey" + (hc == 1 ? "" : "s"));
        }

        private void UpdateStatus(string text) { if (_lblStatus != null) _lblStatus.Text = text ?? ""; }
        private void ShowBalloon(ToolTipIcon icon, string title, string text) { if (_trayIcon != null) _trayIcon.ShowBalloonTip(2000, title, string.IsNullOrEmpty(text) ? "Done." : text, icon); }
        private void SaveConfigQuietly() { try { _config.Save(); } catch { } }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == WM_HOTKEY)
            {
                int id = m.WParam.ToInt32();
                if (id == HOTKEY_CYCLE_ID) { ExecuteCyclePreset(); return; }
                if (id == HOTKEY_QUICK_TOGGLE_ID) { ExecuteToggleSelected(); return; }
                string pid;
                if (_hotkeyIdToPresetId.TryGetValue(id, out pid)) { DisplayPreset p = _config.FindPresetById(pid); if (p != null) ExecuteApplyPreset(p); return; }
                string aid;
                if (_hotkeyIdToAppId.TryGetValue(id, out aid)) { AppShortcut a = _config.FindAppShortcutByIdOrName(aid); if (a != null) RunAppShortcutWithFeedback(a); return; }
            }
            if (m.Msg == WM_DISPLAYCHANGE && _displayRefreshTimer != null) { _displayRefreshTimer.Stop(); _displayRefreshTimer.Start(); }
            if (_showSettingsMessage != 0 && m.Msg == (int)_showSettingsMessage) { ShowSettingsWindow(); return; }
            if (_hyperToggleMessage != 0 && m.Msg == (int)_hyperToggleMessage)
            {
                _config.HyperKeyEnabled = m.WParam.ToInt32() != 0;
                _suppressHyperUi = true;
                if (_chkHyperEnabled != null) _chkHyperEnabled.Checked = _config.HyperKeyEnabled;
                _suppressHyperUi = false;
                if (_hyperEngine != null) _hyperEngine.SyncWithConfig();
                UpdateHyperStatusUi();
                RebuildTrayMenu();
                return;
            }
            if (_awakeToggleMessage != 0 && m.Msg == (int)_awakeToggleMessage)
            {
                if (m.WParam.ToInt32() != 0) SetAwakeAlways();
                else SetAwakeOff();
                return;
            }
            base.WndProc(ref m);
        }
    }
}
