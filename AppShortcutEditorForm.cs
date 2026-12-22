using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

namespace MonitorToggle
{
    public class AppShortcutEditorForm : Form
    {
        private TextBox _txtName;
        private TextBox _txtTarget;
        private TextBox _txtArgs;
        private CheckBox _chkFocus;
        private Label _lblHotkey;
        private Button _btnSetKey;
        private Button _btnSave;

        private bool _recording;
        private uint _mods;
        private uint _vk;
        private readonly string _editId;

        public AppShortcut Result { get; private set; }

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool QueryFullProcessImageName(IntPtr hProcess, int dwFlags, StringBuilder lpExeName, ref int lpdwSize);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr hObject);

        public AppShortcutEditorForm(AppShortcut existing)
        {
            _editId = existing != null ? existing.Id : Guid.NewGuid().ToString("N");
            _mods = existing != null ? existing.HotkeyModifiers : 0;
            _vk = existing != null ? existing.HotkeyVirtualKey : 0;

            Text = existing != null ? "Edit App Shortcut" : "New App Shortcut";
            Font = Theme.FontBody;
            BackColor = Theme.WindowBg;
            ForeColor = Theme.TextPrimary;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            StartPosition = FormStartPosition.CenterParent;
            Icon = Theme.CreateKeystoneIcon(32, false);
            KeyPreview = true;
            AutoScaleMode = AutoScaleMode.None;

            float dpi = 1f;
            using (Graphics g = CreateGraphics()) dpi = Math.Max(1f, g.DpiX / 96f);
            Func<int, int> S = px => (int)Math.Round(px * dpi);

            ClientSize = new Size(S(540), S(380));

            TableLayoutPanel root = new TableLayoutPanel();
            root.Dock = DockStyle.Fill;
            root.Padding = new Padding(S(22), S(18), S(22), S(18));
            root.ColumnCount = 1;
            root.RowCount = 6;
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize)); // Name
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize)); // Target
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize)); // Args
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize)); // Focus checkbox
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize)); // Hotkey
            root.RowStyles.Add(new RowStyle(SizeType.Percent, 100f)); // Footer
            Controls.Add(root);

            // Name
            root.Controls.Add(MakeFieldBlock("App Name", S, out _txtName, existing != null ? existing.Name : ""), 0, 0);

            // Target + Browse + Pick Running
            Panel tgtBlock = new Panel { Dock = DockStyle.Top, Height = S(68), Margin = new Padding(0, 0, 0, S(10)) };
            Label lblT = Theme.CreateLabel("Executable, Folder, URL, or URI (e.g. .exe, https://..., ms-settings:)", Theme.FontSmall, Theme.TextSecondary);
            lblT.Location = new Point(0, 0);
            tgtBlock.Controls.Add(lblT);

            TableLayoutPanel tgtRow = new TableLayoutPanel { Location = new Point(0, S(22)), Size = new Size(S(496), S(38)), ColumnCount = 3, Margin = Padding.Empty };
            tgtRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            tgtRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            tgtRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            RoundedCardPanel tw = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 7f, Dock = DockStyle.Fill, Padding = new Padding(S(10), S(7), S(10), S(6)), Margin = new Padding(0, 0, S(6), S(2)) };
            _txtTarget = new TextBox { Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, BackColor = Theme.InputBg, ForeColor = Theme.TextPrimary, Font = Theme.FontBody, Text = existing != null ? existing.Target : "" };
            tw.Controls.Add(_txtTarget);
            tgtRow.Controls.Add(tw, 0, 0);

            Button btnBrowse = Theme.CreateButton("Browse...", false);
            btnBrowse.Height = S(34);
            btnBrowse.Margin = new Padding(0, S(1), S(6), 0);
            btnBrowse.Click += BtnBrowse_Click;
            tgtRow.Controls.Add(btnBrowse, 1, 0);

            Button btnRunning = Theme.CreateButton("Running \u25BE", false);
            btnRunning.Height = S(34);
            btnRunning.Margin = new Padding(0, S(1), 0, 0);
            btnRunning.Click += delegate { ShowRunningAppsMenu(btnRunning); };
            tgtRow.Controls.Add(btnRunning, 2, 0);

            tgtBlock.Controls.Add(tgtRow);
            root.Controls.Add(tgtBlock, 0, 1);

            // Arguments
            root.Controls.Add(MakeFieldBlock("Arguments (optional)", S, out _txtArgs, existing != null ? existing.Arguments : ""), 0, 2);

            // Focus checkbox
            _chkFocus = Theme.CreateCheck("Focus existing window if already running");
            _chkFocus.Checked = existing != null ? existing.FocusIfRunning : true;
            _chkFocus.Margin = new Padding(0, S(2), 0, S(12));
            root.Controls.Add(_chkFocus, 0, 3);

            // Hotkey block
            Panel hkBlock = new Panel { Dock = DockStyle.Top, Height = S(64), Margin = new Padding(0, 0, 0, S(12)) };
            Label lblH = Theme.CreateLabel("Global Shortcut  (tip: hold CapsLock + a key to bind Hyper + key!)", Theme.FontSmall, Theme.TextSecondary);
            lblH.Location = new Point(0, 0);
            hkBlock.Controls.Add(lblH);

            TableLayoutPanel hkRow = new TableLayoutPanel { Location = new Point(0, S(22)), Size = new Size(S(496), S(36)), ColumnCount = 3 };
            hkRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            hkRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            hkRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            _lblHotkey = new Label { Dock = DockStyle.Fill, BackColor = Theme.InputBg, ForeColor = Theme.Cyan, Font = Theme.FontBodyBold, TextAlign = ContentAlignment.MiddleCenter, Margin = new Padding(0, 0, S(8), 0) };
            _lblHotkey.Text = AppConfig.FormatHotkey(_mods, _vk);
            hkRow.Controls.Add(_lblHotkey, 0, 0);

            _btnSetKey = Theme.CreateButton("Set Shortcut", true);
            _btnSetKey.Height = S(32);
            _btnSetKey.Margin = new Padding(0, S(1), S(6), 0);
            _btnSetKey.Click += delegate { if (_recording) StopRecording(); else StartRecording(); };
            hkRow.Controls.Add(_btnSetKey, 1, 0);

            Button btnClear = Theme.CreateButton("Clear", false);
            btnClear.Height = S(32);
            btnClear.Margin = new Padding(0, S(1), 0, 0);
            btnClear.Click += delegate { _mods = 0; _vk = 0; StopRecording(); };
            hkRow.Controls.Add(btnClear, 2, 0);

            hkBlock.Controls.Add(hkRow);
            root.Controls.Add(hkBlock, 0, 4);

            // Footer
            FlowLayoutPanel foot = new FlowLayoutPanel { Dock = DockStyle.Bottom, FlowDirection = FlowDirection.RightToLeft, AutoSize = true, Margin = Padding.Empty };
            _btnSave = Theme.CreateButton("Save Shortcut", true);
            _btnSave.Height = S(34);
            _btnSave.Click += BtnSave_Click;
            Button btnCancel = Theme.CreateButton("Cancel", false);
            btnCancel.Height = S(34);
            btnCancel.Margin = new Padding(0, 0, S(8), 0);
            btnCancel.DialogResult = DialogResult.Cancel;
            foot.Controls.Add(_btnSave);
            foot.Controls.Add(btnCancel);
            root.Controls.Add(foot, 0, 5);

            CancelButton = btnCancel;
            Load += delegate
            {
                Theme.ApplyDarkTitleBar(this);
                Theme.SetPlaceholder(_txtName, "e.g. Discord, Spotify, Terminal...");
                Theme.SetPlaceholder(_txtTarget, "C:\\...\\app.exe  or  https://...");
                Theme.SetPlaceholder(_txtArgs, "Optional launch flags");
                _txtName.Focus();
            };
        }

        private Panel MakeFieldBlock(string label, Func<int, int> S, out TextBox tb, string value)
        {
            Panel p = new Panel { Dock = DockStyle.Top, Height = S(64), Margin = new Padding(0, 0, 0, S(8)) };
            Label l = Theme.CreateLabel(label, Theme.FontSmall, Theme.TextSecondary);
            l.Location = new Point(0, 0);
            p.Controls.Add(l);
            RoundedCardPanel wrap = new RoundedCardPanel { FillColor = Theme.InputBg, CornerRadius = 7f, Location = new Point(0, S(22)), Size = new Size(S(496), S(34)), Padding = new Padding(S(10), S(7), S(10), S(6)) };
            tb = new TextBox { Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, BackColor = Theme.InputBg, ForeColor = Theme.TextPrimary, Font = Theme.FontBody, Text = value ?? "" };
            wrap.Controls.Add(tb);
            p.Controls.Add(wrap);
            return p;
        }

        private void BtnBrowse_Click(object sender, EventArgs e)
        {
            using (OpenFileDialog ofd = new OpenFileDialog())
            {
                ofd.Title = "Select App or File";
                ofd.Filter = "Applications (*.exe;*.lnk;*.bat;*.cmd)|*.exe;*.lnk;*.bat;*.cmd|All Files (*.*)|*.*";
                if (ofd.ShowDialog(this) == DialogResult.OK)
                {
                    _txtTarget.Text = ofd.FileName;
                    if (string.IsNullOrWhiteSpace(_txtName.Text))
                    {
                        _txtName.Text = Path.GetFileNameWithoutExtension(ofd.FileName);
                    }
                }
            }
        }

        private void ShowRunningAppsMenu(Control anchor)
        {
            ContextMenuStrip menu = new ContextMenuStrip();
            menu.Renderer = Theme.CreateDarkMenuRenderer();
            menu.BackColor = Theme.CardBg;
            menu.ForeColor = Theme.TextPrimary;

            string selfExe = Path.GetFileName(Application.ExecutablePath);
            HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            List<Tuple<string, string>> rows = new List<Tuple<string, string>>();

            Process[] procs = Process.GetProcesses();
            for (int i = 0; i < procs.Length; i++)
            {
                Process p = procs[i];
                try
                {
                    if (p.MainWindowHandle == IntPtr.Zero || string.IsNullOrWhiteSpace(p.MainWindowTitle)) continue;
                    string path = TryGetProcessPath((uint)p.Id);
                    if (string.IsNullOrEmpty(path) || !File.Exists(path)) continue;
                    if (string.Equals(Path.GetFileName(path), selfExe, StringComparison.OrdinalIgnoreCase)) continue;
                    if (!seen.Add(path)) continue;
                    rows.Add(Tuple.Create(p.ProcessName, path));
                }
                catch { }
            }
            rows.Sort((a, b) => string.Compare(a.Item1, b.Item1, StringComparison.OrdinalIgnoreCase));

            if (rows.Count == 0)
            {
                ToolStripMenuItem empty = new ToolStripMenuItem("(No open apps found)") { Enabled = false, ForeColor = Theme.TextMuted };
                menu.Items.Add(empty);
            }
            else
            {
                for (int i = 0; i < rows.Count; i++)
                {
                    string name = rows[i].Item1;
                    string path = rows[i].Item2;
                    ToolStripMenuItem mi = new ToolStripMenuItem(name + "  (" + Path.GetFileName(path) + ")") { ForeColor = Theme.TextPrimary };
                    mi.Click += delegate
                    {
                        _txtTarget.Text = path;
                        if (string.IsNullOrWhiteSpace(_txtName.Text)) _txtName.Text = name;
                    };
                    menu.Items.Add(mi);
                }
            }
            menu.Show(anchor, new Point(0, anchor.Height + 2));
        }

        private static string TryGetProcessPath(uint pid)
        {
            IntPtr h = OpenProcess(0x1000, false, pid);
            if (h == IntPtr.Zero) return "";
            try
            {
                StringBuilder sb = new StringBuilder(512);
                int sz = sb.Capacity;
                return QueryFullProcessImageName(h, 0, sb, ref sz) ? sb.ToString() : "";
            }
            catch { return ""; }
            finally { CloseHandle(h); }
        }

        private void StartRecording()
        {
            _recording = true;
            _btnSetKey.Text = "Cancel (Esc)";
            _lblHotkey.Text = "Press shortcut...";
            Focus();
        }

        private void StopRecording()
        {
            _recording = false;
            _btnSetKey.Text = "Set Shortcut";
            _lblHotkey.Text = AppConfig.FormatHotkey(_mods, _vk);
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (_recording)
            {
                Keys kc = keyData & Keys.KeyCode;
                if (kc == Keys.Escape) { StopRecording(); return true; }
                if (AppConfig.IsModifierKey(kc) || kc == Keys.Capital)
                {
                    uint pending = AppConfig.ReadCurrentModifiers(keyData);
                    _lblHotkey.Text = pending != 0 ? AppConfig.FormatHotkey(pending, 0).Replace("Not set", "...") : "Hold key + letter...";
                    return true;
                }
                uint mods = AppConfig.ReadCurrentModifiers(keyData);
                if (AppConfig.IsPlainTypingKey(mods, kc))
                {
                    if (MessageBox.Show(this, "Bind '" + AppConfig.FormatVirtualKey(kc) + "' alone? It will intercept typing.", "Confirm Single Key", MessageBoxButtons.YesNo, MessageBoxIcon.Warning) != DialogResult.Yes)
                    {
                        _lblHotkey.Text = "Press shortcut...";
                        return true;
                    }
                }
                _mods = mods;
                _vk = (uint)kc;
                StopRecording();
                return true;
            }
            return base.ProcessCmdKey(ref msg, keyData);
        }

        private void BtnSave_Click(object sender, EventArgs e)
        {
            string target = (_txtTarget.Text ?? "").Trim();
            if (string.IsNullOrEmpty(target))
            {
                MessageBox.Show(this, "Please select an app, file, folder, or URL.", "Missing Target", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                return;
            }
            string name = (_txtName.Text ?? "").Trim();
            if (string.IsNullOrEmpty(name))
            {
                try { name = Path.GetFileNameWithoutExtension(target); } catch { name = target; }
                if (string.IsNullOrEmpty(name)) name = target;
            }

            Result = new AppShortcut
            {
                Id = _editId,
                Name = name,
                Target = target,
                Arguments = (_txtArgs.Text ?? "").Trim(),
                FocusIfRunning = _chkFocus.Checked,
                HotkeyModifiers = _mods,
                HotkeyVirtualKey = _vk
            };
            DialogResult = DialogResult.OK;
            Close();
        }
    }
}
