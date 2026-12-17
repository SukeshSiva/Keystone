using System;
using System.Collections.Generic;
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
        private const int WM_HOTKEY = 0x0312;
        private const int WM_DISPLAYCHANGE = 0x007E;
        private const uint MOD_NOREPEAT = 0x4000;

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        [DllImport("user32.dll")]
        private static extern bool DestroyIcon(IntPtr handle);

        private enum RecordTarget
        {
            None,
            Cycle,
            QuickToggle
        }

        private class StartupPresetItem
        {
            public string Id;
            public string Label;
            public StartupPresetItem(string id, string label) { Id = id; Label = label; }
            public override string ToString() { return Label; }
        }

        private readonly AppConfig _config;
        private readonly bool _startMinimized;
        private readonly uint _showSettingsMessage;

        private NotifyIcon _trayIcon;
        private ContextMenuStrip _trayMenu;
        private Icon _iconOn;
        private Icon _iconOff;

        private TabControl _tabs;

        // Tab 1: Presets
        private ListView _presetList;
        private Button _btnApplyPreset;
        private Button _btnNewPreset;
        private Button _btnEditPreset;
        private Button _btnSaveCurrentPreset;
        private Button _btnDeletePreset;
        private Label _lblCycleHotkeyValue;
        private Button _btnSetCycleHotkey;
        private Button _btnClearCycleHotkey;

        // Tab 2: Displays & Quick Toggle
        private ListView _monitorList;
        private Button _btnToggleSelected;
        private Button _btnTurnOn;
        private Button _btnTurnOff;
        private Button _btnRename;
        private Button _btnRefresh;
        private Button _btnForget;
        private Label _lblQuickHotkeyValue;
        private Button _btnSetQuickHotkey;
        private Button _btnClearQuickHotkey;

        // Shared Startup & Automation Card
        private CheckBox _chkStartWithWindows;
        private ComboBox _cmbStartupPreset;
        private CheckBox _chkNotifications;

        private Label _lblStatus;
        private ToolTip _statusTip;

        private RecordTarget _recordTarget = RecordTarget.None;
        private readonly List<int> _registeredHotkeyIds = new List<int>();
        private readonly Dictionary<int, string> _hotkeyIdToPresetId = new Dictionary<int, string>();
        private bool _suppressChecks;
        private bool _suppressStartupCombo;
        private bool _allowClose;
        private bool _didStartupAction;

        private Timer _displayRefreshTimer;
        private Timer _startupActionTimer;
        private List<MonitorInfo> _currentMonitors = new List<MonitorInfo>();

        private readonly Color _bgColor = Color.FromArgb(246, 248, 251);
        private readonly Color _cardColor = Color.White;
        private readonly Color _borderColor = Color.FromArgb(222, 228, 236);
        private readonly Color _accentColor = Color.FromArgb(37, 99, 235);
        private readonly Color _textPrimary = Color.FromArgb(15, 23, 42);
        private readonly Color _textMuted = Color.FromArgb(100, 116, 139);
        private readonly Color _greenText = Color.FromArgb(21, 128, 61);
        private readonly Color _amberText = Color.FromArgb(180, 83, 9);

        public MainForm(AppConfig config, bool startMinimized, uint showSettingsMessage)
        {
            _config = config;
            _startMinimized = startMinimized;
            _showSettingsMessage = showSettingsMessage;

            InitializeIcons();
            InitializeUi();
            InitializeTray();

            _displayRefreshTimer = new Timer();
            _displayRefreshTimer.Interval = 450;
            _displayRefreshTimer.Tick += delegate
            {
                _displayRefreshTimer.Stop();
                RefreshMonitors(true);
            };

            _startupActionTimer = new Timer();
            _startupActionTimer.Interval = 2200;
            _startupActionTimer.Tick += delegate
            {
                _startupActionTimer.Stop();
                RunStartupActionIfConfigured();
            };

            Load += MainForm_Load;
            FormClosing += MainForm_FormClosing;
            KeyUp += MainForm_KeyUp;
            Deactivate += delegate
            {
                if (_recordTarget != RecordTarget.None)
                {
                    StopRecording(false);
                }
            };
        }

        private void InitializeIcons()
        {
            _iconOn = CreateDualMonitorIcon(true);
            _iconOff = CreateDualMonitorIcon(false);
        }

        private static Icon CreateDualMonitorIcon(bool secondaryLit)
        {
            Bitmap bmp = new Bitmap(32, 32);
            using (Graphics g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.Clear(Color.Transparent);

                Rectangle primaryScreen = new Rectangle(2, 6, 17, 13);
                using (SolidBrush fill = new SolidBrush(Color.FromArgb(37, 99, 235)))
                using (Pen border = new Pen(Color.FromArgb(30, 64, 175), 1.6f))
                {
                    FillRoundRect(g, fill, primaryScreen, 2.5f);
                    DrawRoundRect(g, border, primaryScreen, 2.5f);
                }
                using (SolidBrush stand = new SolidBrush(Color.FromArgb(71, 85, 105)))
                {
                    g.FillRectangle(stand, 9, 19, 3, 4);
                    g.FillRectangle(stand, 6, 23, 9, 2);
                }

                Rectangle secondaryScreen = new Rectangle(16, 12, 14, 11);
                if (secondaryLit)
                {
                    using (SolidBrush fill = new SolidBrush(Color.FromArgb(22, 163, 74)))
                    using (Pen border = new Pen(Color.FromArgb(21, 128, 61), 1.6f))
                    {
                        FillRoundRect(g, fill, secondaryScreen, 2.2f);
                        DrawRoundRect(g, border, secondaryScreen, 2.2f);
                    }
                }
                else
                {
                    using (SolidBrush fill = new SolidBrush(Color.FromArgb(226, 232, 240)))
                    using (Pen border = new Pen(Color.FromArgb(100, 116, 139), 1.6f))
                    {
                        FillRoundRect(g, fill, secondaryScreen, 2.2f);
                        DrawRoundRect(g, border, secondaryScreen, 2.2f);
                    }
                    using (Pen slash = new Pen(Color.FromArgb(100, 116, 139), 1.8f))
                    {
                        g.DrawLine(slash, 19, 20, 27, 15);
                    }
                }
                using (SolidBrush stand = new SolidBrush(Color.FromArgb(100, 116, 139)))
                {
                    g.FillRectangle(stand, 22, 23, 2, 3);
                    g.FillRectangle(stand, 19, 26, 8, 2);
                }
            }

            IntPtr hIcon = bmp.GetHicon();
            try
            {
                return (Icon)Icon.FromHandle(hIcon).Clone();
            }
            finally
            {
                DestroyIcon(hIcon);
                bmp.Dispose();
            }
        }

        private static GraphicsPath RoundRectPath(Rectangle rect, float radius)
        {
            GraphicsPath path = new GraphicsPath();
            float d = radius * 2f;
            path.AddArc(rect.X, rect.Y, d, d, 180, 90);
            path.AddArc(rect.Right - d, rect.Y, d, d, 270, 90);
            path.AddArc(rect.Right - d, rect.Bottom - d, d, d, 0, 90);
            path.AddArc(rect.X, rect.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        private static void FillRoundRect(Graphics g, Brush brush, Rectangle rect, float radius)
        {
            using (GraphicsPath p = RoundRectPath(rect, radius)) { g.FillPath(brush, p); }
        }

        private static void DrawRoundRect(Graphics g, Pen pen, Rectangle rect, float radius)
        {
            using (GraphicsPath p = RoundRectPath(rect, radius)) { g.DrawPath(pen, p); }
        }

        private void InitializeUi()
        {
            Text = "MonitorToggle";
            Icon = _iconOn;
            Font = new Font("Segoe UI", 9.2f, FontStyle.Regular);
            BackColor = _bgColor;
            ForeColor = _textPrimary;
            FormBorderStyle = FormBorderStyle.FixedSingle;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            AutoScaleMode = AutoScaleMode.Dpi;
            AutoScaleDimensions = new SizeF(96f, 96f);
            ClientSize = new Size(540, 526);
            KeyPreview = true;

            int pad = 16;
            int contentW = ClientSize.Width - pad * 2;
            int y = 12;

            Label lblTitle = new Label();
            lblTitle.Text = "MonitorToggle";
            lblTitle.Font = new Font("Segoe UI", 14f, FontStyle.Bold);
            lblTitle.ForeColor = _textPrimary;
            lblTitle.Location = new Point(pad, y);
            lblTitle.AutoSize = true;
            Controls.Add(lblTitle);

            Label lblSub = new Label();
            lblSub.Text = "Save display presets, label your TV, and switch setups with a single key.";
            lblSub.Font = new Font("Segoe UI", 8.8f, FontStyle.Regular);
            lblSub.ForeColor = _textMuted;
            lblSub.Location = new Point(pad + 1, y + 27);
            lblSub.AutoSize = true;
            Controls.Add(lblSub);

            y += 52;

            _tabs = new TabControl();
            _tabs.Location = new Point(pad, y);
            _tabs.Size = new Size(contentW, 314);
            _tabs.Font = new Font("Segoe UI", 9.2f, FontStyle.Regular);
            Controls.Add(_tabs);

            BuildPresetsTab();
            BuildDisplaysTab();

            y += 326;

            // Shared Startup & Automation Card
            Panel cardOptions = CreateCard(pad, y, contentW, 92);
            Controls.Add(cardOptions);

            _chkStartWithWindows = new CheckBox();
            _chkStartWithWindows.Text = "Start with Windows (minimized to system tray)";
            _chkStartWithWindows.Location = new Point(14, 10);
            _chkStartWithWindows.AutoSize = true;
            _chkStartWithWindows.Checked = AppConfig.IsStartWithWindowsEnabled();
            _chkStartWithWindows.CheckedChanged += ChkStartWithWindows_CheckedChanged;
            cardOptions.Controls.Add(_chkStartWithWindows);

            Label lblLaunch = new Label();
            lblLaunch.Text = "Apply on launch:";
            lblLaunch.Location = new Point(14, 38);
            lblLaunch.AutoSize = true;
            cardOptions.Controls.Add(lblLaunch);

            _cmbStartupPreset = new ComboBox();
            _cmbStartupPreset.DropDownStyle = ComboBoxStyle.DropDownList;
            _cmbStartupPreset.Location = new Point(122, 34);
            _cmbStartupPreset.Size = new Size(contentW - 136, 25);
            _cmbStartupPreset.SelectedIndexChanged += CmbStartupPreset_SelectedIndexChanged;
            cardOptions.Controls.Add(_cmbStartupPreset);

            _chkNotifications = new CheckBox();
            _chkNotifications.Text = "Show tray notifications when switching";
            _chkNotifications.Location = new Point(14, 64);
            _chkNotifications.AutoSize = true;
            _chkNotifications.Checked = _config.ShowNotifications;
            _chkNotifications.CheckedChanged += delegate
            {
                _config.ShowNotifications = _chkNotifications.Checked;
                SaveConfigQuietly();
            };
            cardOptions.Controls.Add(_chkNotifications);

            y += 102;

            // Footer
            _lblStatus = new Label();
            _lblStatus.Location = new Point(pad, y + 6);
            _lblStatus.Size = new Size(contentW - 180, 22);
            _lblStatus.ForeColor = _textMuted;
            _lblStatus.Font = new Font("Segoe UI", 8.5f, FontStyle.Regular);
            _lblStatus.AutoEllipsis = true;
            Controls.Add(_lblStatus);

            _statusTip = new ToolTip();
            _lblStatus.TextChanged += delegate { if (_statusTip != null) _statusTip.SetToolTip(_lblStatus, _lblStatus.Text); };

            Button btnHide = CreateSecondaryButton("Hide to Tray", contentW + pad - 170, y, 102, 29);
            btnHide.Click += delegate { HideToTray(); };
            Controls.Add(btnHide);

            Button btnQuit = CreateSecondaryButton("Quit", contentW + pad - 60, y, 60, 29);
            btnQuit.Click += delegate { QuitApp(); };
            Controls.Add(btnQuit);
        }

        private void BuildPresetsTab()
        {
            TabPage tab = new TabPage("Presets");
            tab.BackColor = Color.White;
            tab.Padding = new Padding(12);
            _tabs.TabPages.Add(tab);

            int innerW = _tabs.Width - 32;

            _presetList = new ListView();
            _presetList.Location = new Point(12, 12);
            _presetList.Size = new Size(innerW, 146);
            _presetList.View = View.Details;
            _presetList.FullRowSelect = true;
            _presetList.MultiSelect = false;
            _presetList.HeaderStyle = ColumnHeaderStyle.Nonclickable;
            _presetList.BorderStyle = BorderStyle.FixedSingle;
            _presetList.BackColor = Color.White;
            _presetList.Columns.Add("Preset", 122);
            _presetList.Columns.Add("Displays", 204);
            _presetList.Columns.Add("Cycle", 52);
            _presetList.Columns.Add("Shortcut", 88);
            _presetList.SelectedIndexChanged += delegate { UpdatePresetButtons(); };
            _presetList.DoubleClick += delegate { ExecuteApplySelectedPreset(); };
            tab.Controls.Add(_presetList);

            int btnY = 166;
            _btnApplyPreset = CreatePrimaryButton("Apply", 12, btnY, 76, 29);
            _btnApplyPreset.Click += delegate { ExecuteApplySelectedPreset(); };
            tab.Controls.Add(_btnApplyPreset);

            _btnNewPreset = CreateSecondaryButton("New", 94, btnY, 64, 29);
            _btnNewPreset.Click += BtnNewPreset_Click;
            tab.Controls.Add(_btnNewPreset);

            _btnEditPreset = CreateSecondaryButton("Edit", 164, btnY, 64, 29);
            _btnEditPreset.Click += BtnEditPreset_Click;
            tab.Controls.Add(_btnEditPreset);

            _btnSaveCurrentPreset = CreateSecondaryButton("Save Current", 234, btnY, 102, 29);
            _btnSaveCurrentPreset.Click += BtnSaveCurrentPreset_Click;
            tab.Controls.Add(_btnSaveCurrentPreset);

            _btnDeletePreset = CreateSecondaryButton("Delete", 12 + innerW - 70, btnY, 70, 29);
            _btnDeletePreset.Click += BtnDeletePreset_Click;
            tab.Controls.Add(_btnDeletePreset);

            Panel divider = new Panel();
            divider.Location = new Point(12, 206);
            divider.Size = new Size(innerW, 1);
            divider.BackColor = _borderColor;
            tab.Controls.Add(divider);

            Label lblCycleHdr = new Label();
            lblCycleHdr.Text = "Cycle Presets Shortcut";
            lblCycleHdr.Font = new Font("Segoe UI", 9f, FontStyle.Bold);
            lblCycleHdr.Location = new Point(12, 214);
            lblCycleHdr.AutoSize = true;
            tab.Controls.Add(lblCycleHdr);

            _lblCycleHotkeyValue = new Label();
            _lblCycleHotkeyValue.Location = new Point(12, 236);
            _lblCycleHotkeyValue.Size = new Size(214, 29);
            _lblCycleHotkeyValue.BorderStyle = BorderStyle.FixedSingle;
            _lblCycleHotkeyValue.BackColor = Color.FromArgb(241, 245, 249);
            _lblCycleHotkeyValue.Font = new Font("Segoe UI", 9.8f, FontStyle.Bold);
            _lblCycleHotkeyValue.TextAlign = ContentAlignment.MiddleCenter;
            _lblCycleHotkeyValue.Text = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);
            tab.Controls.Add(_lblCycleHotkeyValue);

            _btnSetCycleHotkey = CreatePrimaryButton("Set Cycle Key", 234, 236, 134, 29);
            _btnSetCycleHotkey.Click += delegate
            {
                if (_recordTarget == RecordTarget.Cycle) StopRecording(false);
                else StartRecording(RecordTarget.Cycle);
            };
            tab.Controls.Add(_btnSetCycleHotkey);

            _btnClearCycleHotkey = CreateSecondaryButton("Clear", 376, 236, innerW - 364, 29);
            _btnClearCycleHotkey.Click += delegate { ClearHotkey(RecordTarget.Cycle); };
            tab.Controls.Add(_btnClearCycleHotkey);

            Label lblCycleTip = new Label();
            lblCycleTip.Text = "Press one key (e.g. Pause, F13) to cycle setups marked 'Cycle', or set per-preset keys in Edit.";
            lblCycleTip.Font = new Font("Segoe UI", 7.8f, FontStyle.Regular);
            lblCycleTip.ForeColor = _textMuted;
            lblCycleTip.Location = new Point(12, 268);
            lblCycleTip.AutoSize = true;
            tab.Controls.Add(lblCycleTip);
        }

        private void BuildDisplaysTab()
        {
            TabPage tab = new TabPage("Displays & Quick Toggle");
            tab.BackColor = Color.White;
            tab.Padding = new Padding(12);
            _tabs.TabPages.Add(tab);

            int innerW = _tabs.Width - 32;

            Label lblHint = new Label();
            lblHint.Text = "Check displays for Quick Toggle, or rename one (e.g. \"Gaming TV\").";
            lblHint.Font = new Font("Segoe UI", 8.5f, FontStyle.Regular);
            lblHint.ForeColor = _textMuted;
            lblHint.Location = new Point(12, 12);
            lblHint.AutoSize = true;
            tab.Controls.Add(lblHint);

            _btnRefresh = CreateSecondaryButton("Refresh", 12 + innerW - 72, 7, 72, 25);
            _btnRefresh.Click += delegate { RefreshMonitors(true); UpdateStatus("Display list refreshed."); };
            tab.Controls.Add(_btnRefresh);

            _monitorList = new ListView();
            _monitorList.Location = new Point(12, 36);
            _monitorList.Size = new Size(innerW, 122);
            _monitorList.View = View.Details;
            _monitorList.CheckBoxes = true;
            _monitorList.FullRowSelect = true;
            _monitorList.MultiSelect = false;
            _monitorList.HeaderStyle = ColumnHeaderStyle.Nonclickable;
            _monitorList.BorderStyle = BorderStyle.FixedSingle;
            _monitorList.BackColor = Color.White;
            _monitorList.Columns.Add("Display", 206);
            _monitorList.Columns.Add("Port / Res", 178);
            _monitorList.Columns.Add("Status", 78);
            _monitorList.ItemChecked += MonitorList_ItemChecked;
            _monitorList.SelectedIndexChanged += delegate { UpdateMonitorActionButtons(); };
            tab.Controls.Add(_monitorList);

            int btnY = 166;
            _btnToggleSelected = CreatePrimaryButton("Toggle Checked", 12, btnY, 118, 29);
            _btnToggleSelected.Click += delegate { ExecuteToggleSelected(); };
            tab.Controls.Add(_btnToggleSelected);

            _btnTurnOn = CreateSecondaryButton("ON", 136, btnY, 50, 29);
            _btnTurnOn.Click += delegate { ExecuteSingleAction(true); };
            tab.Controls.Add(_btnTurnOn);

            _btnTurnOff = CreateSecondaryButton("OFF", 192, btnY, 50, 29);
            _btnTurnOff.Click += delegate { ExecuteSingleAction(false); };
            tab.Controls.Add(_btnTurnOff);

            _btnRename = CreateSecondaryButton("Rename", 248, btnY, 74, 29);
            _btnRename.Click += BtnRename_Click;
            tab.Controls.Add(_btnRename);

            _btnForget = CreateSecondaryButton("Forget Offline", 12 + innerW - 102, btnY, 102, 29);
            _btnForget.Enabled = false;
            _btnForget.Click += BtnForget_Click;
            tab.Controls.Add(_btnForget);

            Panel divider = new Panel();
            divider.Location = new Point(12, 206);
            divider.Size = new Size(innerW, 1);
            divider.BackColor = _borderColor;
            tab.Controls.Add(divider);

            Label lblQuickHdr = new Label();
            lblQuickHdr.Text = "Quick Toggle Checked Shortcut";
            lblQuickHdr.Font = new Font("Segoe UI", 9f, FontStyle.Bold);
            lblQuickHdr.Location = new Point(12, 214);
            lblQuickHdr.AutoSize = true;
            tab.Controls.Add(lblQuickHdr);

            _lblQuickHotkeyValue = new Label();
            _lblQuickHotkeyValue.Location = new Point(12, 236);
            _lblQuickHotkeyValue.Size = new Size(214, 29);
            _lblQuickHotkeyValue.BorderStyle = BorderStyle.FixedSingle;
            _lblQuickHotkeyValue.BackColor = Color.FromArgb(241, 245, 249);
            _lblQuickHotkeyValue.Font = new Font("Segoe UI", 9.8f, FontStyle.Bold);
            _lblQuickHotkeyValue.TextAlign = ContentAlignment.MiddleCenter;
            _lblQuickHotkeyValue.Text = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);
            tab.Controls.Add(_lblQuickHotkeyValue);

            _btnSetQuickHotkey = CreatePrimaryButton("Set Toggle Key", 234, 236, 134, 29);
            _btnSetQuickHotkey.Click += delegate
            {
                if (_recordTarget == RecordTarget.QuickToggle) StopRecording(false);
                else StartRecording(RecordTarget.QuickToggle);
            };
            tab.Controls.Add(_btnSetQuickHotkey);

            _btnClearQuickHotkey = CreateSecondaryButton("Clear", 376, 236, innerW - 364, 29);
            _btnClearQuickHotkey.Click += delegate { ClearHotkey(RecordTarget.QuickToggle); };
            tab.Controls.Add(_btnClearQuickHotkey);

            Label lblQuickTip = new Label();
            lblQuickTip.Text = "Turns all checked display(s) ON or OFF together without changing unchecked ones.";
            lblQuickTip.Font = new Font("Segoe UI", 7.8f, FontStyle.Regular);
            lblQuickTip.ForeColor = _textMuted;
            lblQuickTip.Location = new Point(12, 268);
            lblQuickTip.AutoSize = true;
            tab.Controls.Add(lblQuickTip);
        }

        private Panel CreateCard(int x, int y, int w, int h)
        {
            Panel p = new Panel();
            p.Location = new Point(x, y);
            p.Size = new Size(w, h);
            p.BackColor = _cardColor;
            p.Paint += delegate(object sender, PaintEventArgs e)
            {
                using (Pen pen = new Pen(_borderColor, 1f))
                {
                    e.Graphics.DrawRectangle(pen, 0, 0, p.Width - 1, p.Height - 1);
                }
            };
            return p;
        }

        private Button CreatePrimaryButton(string text, int x, int y, int w, int h)
        {
            Button b = new Button();
            b.Text = text;
            b.Location = new Point(x, y);
            b.Size = new Size(w, h);
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderSize = 0;
            b.BackColor = _accentColor;
            b.ForeColor = Color.White;
            b.Font = new Font("Segoe UI", 8.8f, FontStyle.Bold);
            b.Cursor = Cursors.Hand;
            return b;
        }

        private Button CreateSecondaryButton(string text, int x, int y, int w, int h)
        {
            Button b = new Button();
            b.Text = text;
            b.Location = new Point(x, y);
            b.Size = new Size(w, h);
            b.FlatStyle = FlatStyle.Flat;
            b.FlatAppearance.BorderColor = _borderColor;
            b.FlatAppearance.BorderSize = 1;
            b.BackColor = Color.FromArgb(248, 250, 252);
            b.ForeColor = _textPrimary;
            b.Font = new Font("Segoe UI", 8.6f, FontStyle.Regular);
            b.Cursor = Cursors.Hand;
            return b;
        }

        private void InitializeTray()
        {
            _trayMenu = new ContextMenuStrip();
            _trayIcon = new NotifyIcon();
            _trayIcon.Icon = _iconOn;
            _trayIcon.Text = "MonitorToggle";
            _trayIcon.ContextMenuStrip = _trayMenu;
            _trayIcon.Visible = true;
            _trayIcon.DoubleClick += delegate { ShowSettingsWindow(); };
            _trayIcon.MouseClick += delegate(object sender, MouseEventArgs e)
            {
                if (e.Button == MouseButtons.Right)
                {
                    RebuildTrayMenu();
                }
            };
            RebuildTrayMenu();
        }

        private void RebuildTrayMenu()
        {
            _trayMenu.Items.Clear();

            if (_config.Presets != null && _config.Presets.Count > 0)
            {
                List<DisplayPreset> cycle = _config.GetCyclePresets();
                if (cycle.Count > 0)
                {
                    ToolStripMenuItem cycleItem = new ToolStripMenuItem("Cycle Next Preset");
                    cycleItem.Font = new Font(_trayMenu.Font, FontStyle.Bold);
                    if (_config.CycleHotkeyVirtualKey != 0)
                    {
                        cycleItem.ShortcutKeyDisplayString = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);
                    }
                    cycleItem.Click += delegate { ExecuteCyclePreset(); };
                    _trayMenu.Items.Add(cycleItem);
                }

                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    ToolStripMenuItem pItem = new ToolStripMenuItem("Preset: " + p.Name);
                    if (string.Equals(_config.LastAppliedPresetId, p.Id, StringComparison.OrdinalIgnoreCase))
                    {
                        pItem.Checked = true;
                    }
                    if (p.HotkeyVirtualKey != 0)
                    {
                        pItem.ShortcutKeyDisplayString = AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey);
                    }
                    DisplayPreset captured = p;
                    pItem.Click += delegate { ExecuteApplyPreset(captured); };
                    _trayMenu.Items.Add(pItem);
                }

                _trayMenu.Items.Add(new ToolStripSeparator());
            }

            ToolStripMenuItem toggleItem = new ToolStripMenuItem("Toggle Checked Display(s)");
            if (_config.HotkeyVirtualKey != 0)
            {
                toggleItem.ShortcutKeyDisplayString = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);
            }
            toggleItem.Enabled = _config.SelectedMonitorIds.Count > 0;
            toggleItem.Click += delegate { ExecuteToggleSelected(); };
            _trayMenu.Items.Add(toggleItem);

            _trayMenu.Items.Add(new ToolStripSeparator());

            for (int i = 0; i < _currentMonitors.Count; i++)
            {
                MonitorInfo mi = _currentMonitors[i];
                string actionLabel;
                if (!mi.IsConnected) actionLabel = mi.FriendlyName + "  (Offline)";
                else if (mi.IsActive) actionLabel = "Turn OFF: " + mi.FriendlyName + (mi.IsPrimary ? " (Primary)" : "");
                else actionLabel = "Turn ON: " + mi.FriendlyName;

                ToolStripMenuItem item = new ToolStripMenuItem(actionLabel);
                item.Enabled = mi.IsConnected;
                string capturedId = mi.StableId;
                bool targetState = !mi.IsActive;
                item.Click += delegate { ExecuteEnableList(new string[] { capturedId }, targetState); };
                _trayMenu.Items.Add(item);
            }

            _trayMenu.Items.Add(new ToolStripSeparator());

            ToolStripMenuItem settingsItem = new ToolStripMenuItem("Settings...");
            settingsItem.Click += delegate { ShowSettingsWindow(); };
            _trayMenu.Items.Add(settingsItem);

            ToolStripMenuItem exitItem = new ToolStripMenuItem("Exit");
            exitItem.Click += delegate { QuitApp(); };
            _trayMenu.Items.Add(exitItem);
        }

        private void MainForm_Load(object sender, EventArgs e)
        {
            RefreshMonitors(true);
            RefreshPresetsList();
            RefreshStartupPresetDropdown();
            RegisterAllHotkeys(false);

            if (_startMinimized)
            {
                BeginInvoke(new Action(delegate
                {
                    Hide();
                    ShowInTaskbar = false;
                }));
            }

            bool hasStartupPreset = !string.IsNullOrEmpty(_config.StartupPresetId) &&
                                    _config.FindPresetById(_config.StartupPresetId) != null;
            if (hasStartupPreset || (_config.DisconnectSelectedOnLaunch && _config.SelectedMonitorIds.Count > 0))
            {
                _startupActionTimer.Start();
            }
        }

        private void RunStartupActionIfConfigured()
        {
            if (_didStartupAction) return;
            _didStartupAction = true;

            if (!string.IsNullOrEmpty(_config.StartupPresetId))
            {
                if (_config.StartupPresetId == "__DISCONNECT_CHECKED__")
                {
                    RunLegacyStartupDisconnect();
                    return;
                }

                DisplayPreset preset = _config.FindPresetById(_config.StartupPresetId);
                if (preset != null)
                {
                    ExecuteApplyPreset(preset);
                    return;
                }
            }

            if (_config.DisconnectSelectedOnLaunch)
            {
                RunLegacyStartupDisconnect();
            }
        }

        private void RunLegacyStartupDisconnect()
        {
            List<MonitorInfo> mons = DisplayManager.GetMonitors(_config, true);
            int activeCount = 0;
            List<string> toDisable = new List<string>();
            for (int i = 0; i < mons.Count; i++)
            {
                if (mons[i].IsActive)
                {
                    activeCount++;
                    if (_config.IsSelected(mons[i].StableId))
                    {
                        toDisable.Add(mons[i].StableId);
                    }
                }
            }

            if (toDisable.Count == 0) return;
            if (activeCount - toDisable.Count < 1)
            {
                UpdateStatus("Launch disconnect skipped to keep at least one display active.");
                return;
            }

            DisplayActionResult res = DisplayManager.SetMonitorsEnabled(_config, toDisable, false);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void MainForm_FormClosing(object sender, FormClosingEventArgs e)
        {
            if (!_allowClose && e.CloseReason == CloseReason.UserClosing)
            {
                e.Cancel = true;
                HideToTray();
                return;
            }

            if (_statusTip != null) { _statusTip.Dispose(); _statusTip = null; }
            if (_displayRefreshTimer != null) { _displayRefreshTimer.Stop(); _displayRefreshTimer.Dispose(); _displayRefreshTimer = null; }
            if (_startupActionTimer != null) { _startupActionTimer.Stop(); _startupActionTimer.Dispose(); _startupActionTimer = null; }
            UnregisterAllHotkeys();

            if (_trayIcon != null)
            {
                _trayIcon.Visible = false;
                _trayIcon.Dispose();
                _trayIcon = null;
            }
            if (_iconOn != null) { _iconOn.Dispose(); _iconOn = null; }
            if (_iconOff != null) { _iconOff.Dispose(); _iconOff = null; }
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
                ShowBalloon(ToolTipIcon.Info, "MonitorToggle is running", "Use your shortcut key or double-click the tray icon anytime.");
            }
        }

        public void ShowSettingsWindow()
        {
            RefreshMonitors(true);
            RefreshPresetsList();
            RefreshStartupPresetDropdown();
            ShowInTaskbar = true;
            Show();
            if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
            Activate();
            BringToFront();
        }

        private void QuitApp()
        {
            _allowClose = true;
            Close();
            Application.Exit();
        }

        private void RefreshMonitors(bool updateSavedProfiles)
        {
            _currentMonitors = DisplayManager.GetMonitors(_config, updateSavedProfiles);

            string prevId = GetHighlightedMonitorId();
            _suppressChecks = true;
            _monitorList.BeginUpdate();
            _monitorList.Items.Clear();

            bool anyCheckedActive = false;
            bool hasCheckedConnected = false;

            for (int i = 0; i < _currentMonitors.Count; i++)
            {
                MonitorInfo mi = _currentMonitors[i];
                ListViewItem item = new ListViewItem(mi.FriendlyName);
                item.Tag = mi;

                string portRes = mi.ConnectionType;
                if (mi.Width > 0 && mi.Height > 0)
                {
                    portRes = mi.ConnectionType + " \u00B7 " + mi.Width + "\u00D7" + mi.Height;
                }
                item.SubItems.Add(portRes);

                string status;
                if (!mi.IsConnected)
                {
                    status = "Offline";
                    item.ForeColor = _textMuted;
                }
                else if (mi.IsActive)
                {
                    status = mi.IsPrimary ? "Primary" : "ON";
                    item.ForeColor = _greenText;
                }
                else
                {
                    status = "OFF";
                    item.ForeColor = _amberText;
                }
                item.SubItems.Add(status);

                bool isChecked = _config.IsSelected(mi.StableId);
                item.Checked = isChecked;
                if (isChecked && mi.IsConnected)
                {
                    hasCheckedConnected = true;
                    if (mi.IsActive) anyCheckedActive = true;
                }

                if (prevId != null && string.Equals(mi.StableId, prevId, StringComparison.OrdinalIgnoreCase))
                {
                    item.Selected = true;
                }
                _monitorList.Items.Add(item);
            }

            _monitorList.EndUpdate();
            _suppressChecks = false;

            bool iconLit = !hasCheckedConnected || anyCheckedActive;
            if (_trayIcon != null)
            {
                _trayIcon.Icon = iconLit ? _iconOn : _iconOff;
                string tip = "MonitorToggle";
                if (_config.CycleHotkeyVirtualKey != 0)
                {
                    tip += " (Cycle: " + AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey) + ")";
                }
                else if (_config.HotkeyVirtualKey != 0)
                {
                    tip += " (" + AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey) + ")";
                }
                if (tip.Length > 63) tip = tip.Substring(0, 63);
                _trayIcon.Text = tip;
            }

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
                    ListViewItem item = new ListViewItem(p.Name);
                    item.Tag = p;
                    item.SubItems.Add(DisplayManager.BuildPresetSummary(_config, p));
                    item.SubItems.Add(p.IncludeInCycle ? "Yes" : "No");
                    item.SubItems.Add(p.HotkeyVirtualKey != 0 ? AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey) : "\u2014");

                    if (string.Equals(_config.LastAppliedPresetId, p.Id, StringComparison.OrdinalIgnoreCase))
                    {
                        item.ForeColor = _accentColor;
                    }
                    if (prevId != null && string.Equals(p.Id, prevId, StringComparison.OrdinalIgnoreCase))
                    {
                        item.Selected = true;
                    }
                    _presetList.Items.Add(item);
                }
            }

            _presetList.EndUpdate();
            UpdatePresetButtons();
        }

        private void RefreshStartupPresetDropdown()
        {
            if (_cmbStartupPreset == null) return;
            _suppressStartupCombo = true;
            _cmbStartupPreset.Items.Clear();
            _cmbStartupPreset.Items.Add(new StartupPresetItem("", "(Do nothing on launch)"));
            _cmbStartupPreset.Items.Add(new StartupPresetItem("__DISCONNECT_CHECKED__", "Disconnect checked display(s)"));

            int selectedIdx = 0;
            if (_config.DisconnectSelectedOnLaunch && string.IsNullOrEmpty(_config.StartupPresetId))
            {
                selectedIdx = 1;
            }
            else if (_config.StartupPresetId == "__DISCONNECT_CHECKED__")
            {
                selectedIdx = 1;
            }

            if (_config.Presets != null)
            {
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    int idx = _cmbStartupPreset.Items.Add(new StartupPresetItem(p.Id, "Apply preset: " + p.Name));
                    if (string.Equals(_config.StartupPresetId, p.Id, StringComparison.OrdinalIgnoreCase))
                    {
                        selectedIdx = idx;
                    }
                }
            }

            _cmbStartupPreset.SelectedIndex = selectedIdx;
            _suppressStartupCombo = false;
        }

        private void CmbStartupPreset_SelectedIndexChanged(object sender, EventArgs e)
        {
            if (_suppressStartupCombo) return;
            StartupPresetItem item = _cmbStartupPreset.SelectedItem as StartupPresetItem;
            if (item == null) return;

            if (item.Id == "__DISCONNECT_CHECKED__")
            {
                _config.StartupPresetId = "__DISCONNECT_CHECKED__";
                _config.DisconnectSelectedOnLaunch = true;
            }
            else
            {
                _config.StartupPresetId = item.Id;
                _config.DisconnectSelectedOnLaunch = false;
            }
            SaveConfigQuietly();
            UpdateStatus("Launch action updated.");
        }

        private DisplayPreset GetSelectedPreset()
        {
            if (_presetList == null || _presetList.SelectedItems.Count == 0) return null;
            return _presetList.SelectedItems[0].Tag as DisplayPreset;
        }

        private string GetSelectedPresetId()
        {
            DisplayPreset p = GetSelectedPreset();
            return p != null ? p.Id : null;
        }

        private void UpdatePresetButtons()
        {
            bool hasSel = (GetSelectedPreset() != null);
            _btnApplyPreset.Enabled = hasSel;
            _btnEditPreset.Enabled = hasSel;
            _btnDeletePreset.Enabled = hasSel;
        }

        private void BtnNewPreset_Click(object sender, EventArgs e)
        {
            OpenPresetEditor(null);
        }

        private void BtnEditPreset_Click(object sender, EventArgs e)
        {
            DisplayPreset sel = GetSelectedPreset();
            if (sel == null) return;
            OpenPresetEditor(sel);
        }

        private void BtnSaveCurrentPreset_Click(object sender, EventArgs e)
        {
            string defaultName = (_config.Presets.Count == 0) ? "Monitor Mode" : ("Setup " + (_config.Presets.Count + 1));
            DisplayPreset captured = DisplayManager.CapturePresetFromCurrent(_config, defaultName);
            OpenPresetEditor(captured);
        }

        private void OpenPresetEditor(DisplayPreset presetToEdit)
        {
            UnregisterAllHotkeys();
            try
            {
                using (PresetEditorForm dlg = new PresetEditorForm(_config, _currentMonitors, presetToEdit))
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
            finally
            {
                RegisterAllHotkeys(true);
            }
        }

        private void BtnDeletePreset_Click(object sender, EventArgs e)
        {
            DisplayPreset sel = GetSelectedPreset();
            if (sel == null) return;
            DialogResult choice = MessageBox.Show(
                this,
                "Delete preset '" + sel.Name + "'?",
                "Confirm Delete",
                MessageBoxButtons.YesNo,
                MessageBoxIcon.Question);
            if (choice != DialogResult.Yes) return;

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

            string input = ShowSimpleInputDialog(
                "Rename Display",
                "Friendly label for " + (string.IsNullOrEmpty(sel.HardwareName) ? sel.FriendlyName : sel.HardwareName) + "\n(leave blank to reset to hardware name):",
                sel.FriendlyName);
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
                dlg.Font = new Font("Segoe UI", 9.2f, FontStyle.Regular);
                dlg.BackColor = _bgColor;
                dlg.FormBorderStyle = FormBorderStyle.FixedDialog;
                dlg.MaximizeBox = false;
                dlg.MinimizeBox = false;
                dlg.StartPosition = FormStartPosition.CenterParent;
                dlg.ClientSize = new Size(360, 146);

                Label lbl = new Label();
                lbl.Text = prompt;
                lbl.Location = new Point(16, 14);
                lbl.Size = new Size(328, 38);
                dlg.Controls.Add(lbl);

                TextBox txt = new TextBox();
                txt.Text = defaultValue ?? "";
                txt.Location = new Point(16, 58);
                txt.Size = new Size(328, 25);
                dlg.Controls.Add(txt);

                Button btnOk = CreatePrimaryButton("Save", 184, 98, 76, 29);
                btnOk.DialogResult = DialogResult.OK;
                dlg.Controls.Add(btnOk);

                Button btnCancel = CreateSecondaryButton("Cancel", 268, 98, 76, 29);
                btnCancel.DialogResult = DialogResult.Cancel;
                dlg.Controls.Add(btnCancel);

                dlg.AcceptButton = btnOk;
                dlg.CancelButton = btnCancel;
                if (dlg.ShowDialog(this) == DialogResult.OK)
                {
                    return txt.Text;
                }
                return null;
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
            UpdateDefaultStatusText();
        }

        private MonitorInfo GetHighlightedMonitor()
        {
            if (_monitorList == null || _monitorList.SelectedItems.Count == 0) return null;
            return _monitorList.SelectedItems[0].Tag as MonitorInfo;
        }

        private string GetHighlightedMonitorId()
        {
            MonitorInfo mi = GetHighlightedMonitor();
            return mi != null ? mi.StableId : null;
        }

        private void UpdateMonitorActionButtons()
        {
            MonitorInfo sel = GetHighlightedMonitor();
            bool hasChecked = _config.SelectedMonitorIds.Count > 0;
            _btnToggleSelected.Enabled = hasChecked;
            _btnTurnOn.Enabled = (sel != null && sel.IsConnected && !sel.IsActive) || (sel == null && hasChecked);
            _btnTurnOff.Enabled = (sel != null && sel.IsConnected && sel.IsActive) || (sel == null && hasChecked);
            _btnRename.Enabled = (sel != null);
            _btnForget.Enabled = (sel != null && !sel.IsConnected);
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

        private void ExecuteApplySelectedPreset()
        {
            DisplayPreset sel = GetSelectedPreset();
            if (sel == null) return;
            ExecuteApplyPreset(sel);
        }

        private void ExecuteApplyPreset(DisplayPreset preset)
        {
            DisplayActionResult res = DisplayManager.ApplyPreset(_config, preset);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void ExecuteCyclePreset()
        {
            DisplayActionResult res = DisplayManager.CyclePreset(_config);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void ExecuteToggleSelected()
        {
            DisplayActionResult res = DisplayManager.ToggleMonitors(_config, _config.SelectedMonitorIds);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void ExecuteSingleAction(bool turnOn)
        {
            MonitorInfo sel = GetHighlightedMonitor();
            IList<string> ids = (sel != null) ? (IList<string>)new string[] { sel.StableId } : _config.SelectedMonitorIds;
            ExecuteEnableList(ids, turnOn);
        }

        private void ExecuteEnableList(IList<string> ids, bool turnOn)
        {
            DisplayActionResult res = DisplayManager.SetMonitorsEnabled(_config, ids, turnOn);
            RefreshMonitors(false);
            NotifyActionResult(res);
        }

        private void NotifyActionResult(DisplayActionResult res)
        {
            UpdateStatus(res.Message);
            if (_config.ShowNotifications)
            {
                ShowBalloon(res.Success ? ToolTipIcon.Info : ToolTipIcon.Warning, "MonitorToggle", res.Message);
            }
        }

        private void StartRecording(RecordTarget target)
        {
            _recordTarget = target;
            UnregisterAllHotkeys();

            if (target == RecordTarget.Cycle)
            {
                _btnSetCycleHotkey.Text = "Cancel (Esc)";
                _lblCycleHotkeyValue.Text = "Press a key...";
                _lblCycleHotkeyValue.BackColor = Color.FromArgb(219, 234, 254);
            }
            else if (target == RecordTarget.QuickToggle)
            {
                _btnSetQuickHotkey.Text = "Cancel (Esc)";
                _lblQuickHotkeyValue.Text = "Press a key...";
                _lblQuickHotkeyValue.BackColor = Color.FromArgb(219, 234, 254);
            }
            Focus();
        }

        private void StopRecording(bool showFeedback)
        {
            _recordTarget = RecordTarget.None;
            _btnSetCycleHotkey.Text = "Set Cycle Key";
            _lblCycleHotkeyValue.BackColor = Color.FromArgb(241, 245, 249);
            _lblCycleHotkeyValue.Text = AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey);

            _btnSetQuickHotkey.Text = "Set Toggle Key";
            _lblQuickHotkeyValue.BackColor = Color.FromArgb(241, 245, 249);
            _lblQuickHotkeyValue.Text = AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey);

            RegisterAllHotkeys(showFeedback);
        }

        private void ClearHotkey(RecordTarget target)
        {
            if (target == RecordTarget.Cycle)
            {
                _config.CycleHotkeyModifiers = 0;
                _config.CycleHotkeyVirtualKey = 0;
            }
            else if (target == RecordTarget.QuickToggle)
            {
                _config.HotkeyModifiers = 0;
                _config.HotkeyVirtualKey = 0;
            }
            SaveConfigQuietly();
            StopRecording(false);
            RebuildTrayMenu();
            UpdateStatus("Shortcut cleared.");
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (_recordTarget != RecordTarget.None)
            {
                Keys keyCode = keyData & Keys.KeyCode;
                if (keyCode == Keys.Escape)
                {
                    StopRecording(false);
                    UpdateStatus("Shortcut recording cancelled.");
                    return true;
                }

                Label targetLabel = (_recordTarget == RecordTarget.Cycle) ? _lblCycleHotkeyValue : _lblQuickHotkeyValue;
                if (AppConfig.IsModifierKey(keyCode))
                {
                    uint pendingMods = AppConfig.ReadCurrentModifiers(keyData);
                    targetLabel.Text = AppConfig.FormatHotkey(pendingMods, 0).Replace("Not set", "...");
                    return true;
                }

                uint mods = AppConfig.ReadCurrentModifiers(keyData);
                if (AppConfig.IsPlainTypingKey(mods, keyCode))
                {
                    DialogResult choice = MessageBox.Show(
                        this,
                        "Binding '" + AppConfig.FormatVirtualKey(keyCode) + "' by itself will intercept that key while typing in other apps.\n\nUse it anyway?",
                        "Confirm Single Key Shortcut",
                        MessageBoxButtons.YesNo,
                        MessageBoxIcon.Warning);
                    if (choice != DialogResult.Yes)
                    {
                        targetLabel.Text = "Press a key...";
                        return true;
                    }
                }

                SaveRecordedKey(mods, (uint)keyCode);
                return true;
            }
            return base.ProcessCmdKey(ref msg, keyData);
        }

        private void MainForm_KeyUp(object sender, KeyEventArgs e)
        {
            if (_recordTarget != RecordTarget.None && e.KeyCode == Keys.PrintScreen)
            {
                uint mods = AppConfig.ReadCurrentModifiers(e.KeyData);
                SaveRecordedKey(mods, (uint)Keys.PrintScreen);
                e.Handled = true;
            }
        }

        private void SaveRecordedKey(uint mods, uint vk)
        {
            if (_recordTarget == RecordTarget.Cycle)
            {
                _config.CycleHotkeyModifiers = mods;
                _config.CycleHotkeyVirtualKey = vk;
            }
            else if (_recordTarget == RecordTarget.QuickToggle)
            {
                _config.HotkeyModifiers = mods;
                _config.HotkeyVirtualKey = vk;
            }
            SaveConfigQuietly();
            StopRecording(true);
            RebuildTrayMenu();
        }

        private void RegisterAllHotkeys(bool showPopupOnError)
        {
            UnregisterAllHotkeys();
            if (!IsHandleCreated) return;

            List<string> failures = new List<string>();
            if (_config.CycleHotkeyVirtualKey != 0)
            {
                if (!TryRegister(HOTKEY_CYCLE_ID, _config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey))
                {
                    failures.Add("Cycle (" + AppConfig.FormatHotkey(_config.CycleHotkeyModifiers, _config.CycleHotkeyVirtualKey) + ")");
                }
            }

            if (_config.HotkeyVirtualKey != 0)
            {
                if (!TryRegister(HOTKEY_QUICK_TOGGLE_ID, _config.HotkeyModifiers, _config.HotkeyVirtualKey))
                {
                    failures.Add("Quick Toggle (" + AppConfig.FormatHotkey(_config.HotkeyModifiers, _config.HotkeyVirtualKey) + ")");
                }
            }

            if (_config.Presets != null)
            {
                for (int i = 0; i < _config.Presets.Count; i++)
                {
                    DisplayPreset p = _config.Presets[i];
                    if (p.HotkeyVirtualKey == 0) continue;
                    int id = HOTKEY_PRESET_BASE_ID + i;
                    if (TryRegister(id, p.HotkeyModifiers, p.HotkeyVirtualKey))
                    {
                        _hotkeyIdToPresetId[id] = p.Id;
                    }
                    else
                    {
                        failures.Add(p.Name + " (" + AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey) + ")");
                    }
                }
            }

            if (failures.Count > 0)
            {
                string msg = "Shortcut unavailable: " + string.Join(", ", failures.ToArray());
                UpdateStatus(msg);
                if (showPopupOnError)
                {
                    MessageBox.Show(this, msg + "\n\nPick a different key (already used or reserved).", "Shortcut Unavailable", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                }
            }
            else
            {
                UpdateDefaultStatusText();
            }
        }

        private bool TryRegister(int id, uint mods, uint vk)
        {
            bool ok = RegisterHotKey(Handle, id, mods | MOD_NOREPEAT, vk);
            if (ok) _registeredHotkeyIds.Add(id);
            return ok;
        }

        private void UnregisterAllHotkeys()
        {
            if (IsHandleCreated)
            {
                for (int i = 0; i < _registeredHotkeyIds.Count; i++)
                {
                    UnregisterHotKey(Handle, _registeredHotkeyIds[i]);
                }
            }
            _registeredHotkeyIds.Clear();
            _hotkeyIdToPresetId.Clear();
        }

        private void ChkStartWithWindows_CheckedChanged(object sender, EventArgs e)
        {
            bool ok = AppConfig.SetStartWithWindows(_chkStartWithWindows.Checked, Application.ExecutablePath);
            if (!ok)
            {
                UpdateStatus("Could not update Windows startup entry.");
            }
            else
            {
                UpdateStatus(_chkStartWithWindows.Checked ? "Added to Windows startup." : "Removed from Windows startup.");
            }
        }

        private void UpdateDefaultStatusText()
        {
            int regCount = _registeredHotkeyIds.Count;
            int presetCount = (_config.Presets != null) ? _config.Presets.Count : 0;
            if (regCount > 0)
            {
                UpdateStatus("Ready \u00B7 " + regCount + " shortcut" + (regCount == 1 ? "" : "s") + " active \u00B7 " + presetCount + " preset" + (presetCount == 1 ? "" : "s"));
            }
            else if (presetCount > 0)
            {
                UpdateStatus(presetCount + " preset" + (presetCount == 1 ? "" : "s") + " saved. Assign a Cycle or preset shortcut.");
            }
            else
            {
                UpdateStatus("Create a preset or check displays in tab 2 to get started.");
            }
        }

        private void UpdateStatus(string text)
        {
            if (_lblStatus != null) _lblStatus.Text = text ?? "";
        }

        private void ShowBalloon(ToolTipIcon icon, string title, string text)
        {
            if (_trayIcon == null) return;
            _trayIcon.BalloonTipIcon = icon;
            _trayIcon.BalloonTipTitle = title;
            _trayIcon.BalloonTipText = string.IsNullOrEmpty(text) ? "Done." : text;
            _trayIcon.ShowBalloonTip(2000);
        }

        private void SaveConfigQuietly()
        {
            try { _config.Save(); } catch { }
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == WM_HOTKEY)
            {
                int id = m.WParam.ToInt32();
                if (id == HOTKEY_CYCLE_ID)
                {
                    ExecuteCyclePreset();
                    return;
                }
                if (id == HOTKEY_QUICK_TOGGLE_ID)
                {
                    ExecuteToggleSelected();
                    return;
                }
                string presetId;
                if (_hotkeyIdToPresetId.TryGetValue(id, out presetId))
                {
                    DisplayPreset p = _config.FindPresetById(presetId);
                    if (p != null) ExecuteApplyPreset(p);
                    return;
                }
            }
            if (m.Msg == WM_DISPLAYCHANGE)
            {
                if (_displayRefreshTimer != null)
                {
                    _displayRefreshTimer.Stop();
                    _displayRefreshTimer.Start();
                }
            }
            if (_showSettingsMessage != 0 && m.Msg == (int)_showSettingsMessage)
            {
                ShowSettingsWindow();
                return;
            }
            base.WndProc(ref m);
        }
    }
}
