using System;
using System.Collections.Generic;
using System.Drawing;
using System.Windows.Forms;

namespace MonitorToggle
{
    public class PresetEditorForm : Form
    {
        private readonly AppConfig _config;
        private readonly List<MonitorInfo> _monitors;
        private readonly DisplayPreset _editing;

        private TextBox _txtName;
        private ListView _listMonitors;
        private ComboBox _cmbPrimary;
        private CheckBox _chkIncludeInCycle;
        private CheckBox _chkDisableUnlisted;
        private Label _lblHotkey;
        private Button _btnSetKey;
        private Button _btnClearKey;

        private bool _isRecording;
        private uint _pendingMods;
        private uint _pendingVk;
        private bool _suppressUi;

        public DisplayPreset ResultPreset { get; private set; }

        private class PrimaryItem
        {
            public string StableId;
            public string Label;
            public PrimaryItem(string id, string label) { StableId = id; Label = label; }
            public override string ToString() { return Label; }
        }

        public PresetEditorForm(AppConfig config, List<MonitorInfo> monitors, DisplayPreset presetToEdit)
        {
            _config = config;
            _monitors = monitors ?? new List<MonitorInfo>();
            _editing = (presetToEdit != null) ? presetToEdit.Clone() : new DisplayPreset();
            _pendingMods = _editing.HotkeyModifiers;
            _pendingVk = _editing.HotkeyVirtualKey;

            BuildUi(presetToEdit == null);
            PopulateMonitors();
            RefreshPrimaryDropdown();
        }

        private void BuildUi(bool isNew)
        {
            Text = isNew ? "New Preset" : "Edit Preset";
            Font = new Font("Segoe UI", 9.2f, FontStyle.Regular);
            BackColor = Color.FromArgb(246, 248, 251);
            ForeColor = Color.FromArgb(15, 23, 42);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            MinimizeBox = false;
            StartPosition = FormStartPosition.CenterParent;
            AutoScaleMode = AutoScaleMode.Dpi;
            AutoScaleDimensions = new SizeF(96f, 96f);
            ClientSize = new Size(446, 404);
            KeyPreview = true;

            int pad = 16;
            int w = ClientSize.Width - pad * 2;
            int y = 14;

            Label lblName = new Label();
            lblName.Text = "Preset name";
            lblName.Font = new Font("Segoe UI", 9f, FontStyle.Bold);
            lblName.Location = new Point(pad, y);
            lblName.AutoSize = true;
            Controls.Add(lblName);

            _txtName = new TextBox();
            _txtName.Location = new Point(pad, y + 20);
            _txtName.Size = new Size(w, 26);
            _txtName.Text = _editing.Name;
            Controls.Add(_txtName);

            y += 56;

            Label lblMons = new Label();
            lblMons.Text = "Checked = ON in this preset   \u00B7   Unchecked = OFF";
            lblMons.Font = new Font("Segoe UI", 8.8f, FontStyle.Bold);
            lblMons.Location = new Point(pad, y);
            lblMons.AutoSize = true;
            Controls.Add(lblMons);

            _listMonitors = new ListView();
            _listMonitors.Location = new Point(pad, y + 20);
            _listMonitors.Size = new Size(w, 130);
            _listMonitors.View = View.Details;
            _listMonitors.CheckBoxes = true;
            _listMonitors.FullRowSelect = true;
            _listMonitors.HeaderStyle = ColumnHeaderStyle.Nonclickable;
            _listMonitors.BorderStyle = BorderStyle.FixedSingle;
            _listMonitors.BackColor = Color.White;
            _listMonitors.Columns.Add("Display", 224);
            _listMonitors.Columns.Add("Port", 98);
            _listMonitors.Columns.Add("State", 74);
            _listMonitors.ItemChecked += delegate
            {
                if (!_suppressUi) RefreshPrimaryDropdown();
            };
            Controls.Add(_listMonitors);

            y += 158;

            Label lblPri = new Label();
            lblPri.Text = "Primary display:";
            lblPri.Location = new Point(pad, y + 4);
            lblPri.AutoSize = true;
            Controls.Add(lblPri);

            _cmbPrimary = new ComboBox();
            _cmbPrimary.DropDownStyle = ComboBoxStyle.DropDownList;
            _cmbPrimary.Location = new Point(pad + 108, y);
            _cmbPrimary.Size = new Size(w - 108, 25);
            Controls.Add(_cmbPrimary);

            y += 34;

            _chkIncludeInCycle = new CheckBox();
            _chkIncludeInCycle.Text = "Include in Cycle shortcut";
            _chkIncludeInCycle.Location = new Point(pad, y);
            _chkIncludeInCycle.AutoSize = true;
            _chkIncludeInCycle.Checked = _editing.IncludeInCycle;
            Controls.Add(_chkIncludeInCycle);

            y += 24;

            _chkDisableUnlisted = new CheckBox();
            _chkDisableUnlisted.Text = "Turn off any other displays not listed above";
            _chkDisableUnlisted.Location = new Point(pad, y);
            _chkDisableUnlisted.AutoSize = true;
            _chkDisableUnlisted.Checked = _editing.DisableUnlisted;
            Controls.Add(_chkDisableUnlisted);

            y += 30;

            Label lblKeyHdr = new Label();
            lblKeyHdr.Text = "Dedicated shortcut (optional)";
            lblKeyHdr.Font = new Font("Segoe UI", 8.8f, FontStyle.Bold);
            lblKeyHdr.Location = new Point(pad, y);
            lblKeyHdr.AutoSize = true;
            Controls.Add(lblKeyHdr);

            _lblHotkey = new Label();
            _lblHotkey.Location = new Point(pad, y + 20);
            _lblHotkey.Size = new Size(202, 28);
            _lblHotkey.BorderStyle = BorderStyle.FixedSingle;
            _lblHotkey.BackColor = Color.White;
            _lblHotkey.Font = new Font("Segoe UI", 9.5f, FontStyle.Bold);
            _lblHotkey.TextAlign = ContentAlignment.MiddleCenter;
            _lblHotkey.Text = AppConfig.FormatHotkey(_pendingMods, _pendingVk);
            Controls.Add(_lblHotkey);

            _btnSetKey = new Button();
            _btnSetKey.Text = "Set Key";
            _btnSetKey.Location = new Point(pad + 210, y + 20);
            _btnSetKey.Size = new Size(112, 28);
            _btnSetKey.FlatStyle = FlatStyle.Flat;
            _btnSetKey.FlatAppearance.BorderSize = 0;
            _btnSetKey.BackColor = Color.FromArgb(37, 99, 235);
            _btnSetKey.ForeColor = Color.White;
            _btnSetKey.Font = new Font("Segoe UI", 8.8f, FontStyle.Bold);
            _btnSetKey.Cursor = Cursors.Hand;
            _btnSetKey.Click += delegate
            {
                if (_isRecording) StopRecording();
                else StartRecording();
            };
            Controls.Add(_btnSetKey);

            _btnClearKey = new Button();
            _btnClearKey.Text = "Clear";
            _btnClearKey.Location = new Point(pad + 330, y + 20);
            _btnClearKey.Size = new Size(84, 28);
            _btnClearKey.FlatStyle = FlatStyle.Flat;
            _btnClearKey.FlatAppearance.BorderColor = Color.FromArgb(222, 228, 236);
            _btnClearKey.BackColor = Color.White;
            _btnClearKey.Cursor = Cursors.Hand;
            _btnClearKey.Click += delegate
            {
                _isRecording = false;
                _btnSetKey.Text = "Set Key";
                _pendingMods = 0;
                _pendingVk = 0;
                _lblHotkey.BackColor = Color.White;
                _lblHotkey.Text = "Not set";
            };
            Controls.Add(_btnClearKey);

            y += 60;

            Button btnSave = new Button();
            btnSave.Text = "Save Preset";
            btnSave.Location = new Point(pad + w - 196, y);
            btnSave.Size = new Size(106, 30);
            btnSave.FlatStyle = FlatStyle.Flat;
            btnSave.FlatAppearance.BorderSize = 0;
            btnSave.BackColor = Color.FromArgb(37, 99, 235);
            btnSave.ForeColor = Color.White;
            btnSave.Font = new Font("Segoe UI", 9f, FontStyle.Bold);
            btnSave.Cursor = Cursors.Hand;
            btnSave.Click += BtnSave_Click;
            Controls.Add(btnSave);

            Button btnCancel = new Button();
            btnCancel.Text = "Cancel";
            btnCancel.Location = new Point(pad + w - 82, y);
            btnCancel.Size = new Size(82, 30);
            btnCancel.FlatStyle = FlatStyle.Flat;
            btnCancel.FlatAppearance.BorderColor = Color.FromArgb(222, 228, 236);
            btnCancel.BackColor = Color.White;
            btnCancel.Cursor = Cursors.Hand;
            btnCancel.DialogResult = DialogResult.Cancel;
            Controls.Add(btnCancel);

            CancelButton = btnCancel;
            KeyUp += PresetEditorForm_KeyUp;
        }

        private void PopulateMonitors()
        {
            _suppressUi = true;
            _listMonitors.BeginUpdate();
            _listMonitors.Items.Clear();

            for (int i = 0; i < _monitors.Count; i++)
            {
                MonitorInfo mi = _monitors[i];
                ListViewItem item = new ListViewItem(mi.FriendlyName);
                item.Tag = mi;
                item.SubItems.Add(mi.ConnectionType);
                string state = !mi.IsConnected ? "Offline" : (mi.IsActive ? (mi.IsPrimary ? "Primary" : "ON") : "OFF");
                item.SubItems.Add(state);
                if (!mi.IsConnected) item.ForeColor = Color.FromArgb(100, 116, 139);

                PresetMonitorState saved = _editing.FindMonitorState(mi.StableId);
                if (saved != null) item.Checked = saved.Enabled;
                else item.Checked = mi.IsActive;

                _listMonitors.Items.Add(item);
            }

            _listMonitors.EndUpdate();
            _suppressUi = false;
        }

        private void RefreshPrimaryDropdown()
        {
            string prevId = "";
            PrimaryItem cur = _cmbPrimary.SelectedItem as PrimaryItem;
            if (cur != null) prevId = cur.StableId;
            if (string.IsNullOrEmpty(prevId)) prevId = _editing.PrimaryStableId;

            _cmbPrimary.Items.Clear();
            _cmbPrimary.Items.Add(new PrimaryItem("", "(Auto / keep current)"));

            int selectIdx = 0;
            for (int i = 0; i < _listMonitors.Items.Count; i++)
            {
                ListViewItem item = _listMonitors.Items[i];
                if (!item.Checked) continue;
                MonitorInfo mi = item.Tag as MonitorInfo;
                if (mi == null) continue;
                int idx = _cmbPrimary.Items.Add(new PrimaryItem(mi.StableId, mi.FriendlyName));
                if (!string.IsNullOrEmpty(prevId) && string.Equals(mi.StableId, prevId, StringComparison.OrdinalIgnoreCase))
                {
                    selectIdx = idx;
                }
            }
            _cmbPrimary.SelectedIndex = selectIdx;
        }

        private void StartRecording()
        {
            _isRecording = true;
            _btnSetKey.Text = "Cancel (Esc)";
            _lblHotkey.BackColor = Color.FromArgb(219, 234, 254);
            _lblHotkey.Text = "Press a key...";
        }

        private void StopRecording()
        {
            _isRecording = false;
            _btnSetKey.Text = "Set Key";
            _lblHotkey.BackColor = Color.White;
            _lblHotkey.Text = AppConfig.FormatHotkey(_pendingMods, _pendingVk);
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (_isRecording)
            {
                Keys keyCode = keyData & Keys.KeyCode;
                if (keyCode == Keys.Escape)
                {
                    StopRecording();
                    return true;
                }
                if (AppConfig.IsModifierKey(keyCode))
                {
                    uint modsPreview = AppConfig.ReadCurrentModifiers(keyData);
                    _lblHotkey.Text = AppConfig.FormatHotkey(modsPreview, 0).Replace("Not set", "...");
                    return true;
                }

                uint mods = AppConfig.ReadCurrentModifiers(keyData);
                if (AppConfig.IsPlainTypingKey(mods, keyCode))
                {
                    DialogResult choice = MessageBox.Show(
                        this,
                        "Binding '" + AppConfig.FormatVirtualKey(keyCode) + "' alone will block that key while typing.\n\nUse it anyway?",
                        "Confirm Single Key Shortcut",
                        MessageBoxButtons.YesNo,
                        MessageBoxIcon.Warning);
                    if (choice != DialogResult.Yes)
                    {
                        _lblHotkey.Text = "Press a key...";
                        return true;
                    }
                }

                _pendingMods = mods;
                _pendingVk = (uint)keyCode;
                StopRecording();
                return true;
            }
            return base.ProcessCmdKey(ref msg, keyData);
        }

        private void PresetEditorForm_KeyUp(object sender, KeyEventArgs e)
        {
            if (_isRecording && e.KeyCode == Keys.PrintScreen)
            {
                _pendingMods = AppConfig.ReadCurrentModifiers(e.KeyData);
                _pendingVk = (uint)Keys.PrintScreen;
                StopRecording();
                e.Handled = true;
            }
        }

        private void BtnSave_Click(object sender, EventArgs e)
        {
            string name = (_txtName.Text ?? "").Trim();
            if (name.Length == 0)
            {
                MessageBox.Show(this, "Enter a name for this preset (for example: Monitor Mode or TV Mode).", "Preset Name Required", MessageBoxButtons.OK, MessageBoxIcon.Information);
                _txtName.Focus();
                return;
            }

            int checkedCount = 0;
            List<PresetMonitorState> states = new List<PresetMonitorState>();
            for (int i = 0; i < _listMonitors.Items.Count; i++)
            {
                ListViewItem item = _listMonitors.Items[i];
                MonitorInfo mi = item.Tag as MonitorInfo;
                if (mi == null) continue;
                states.Add(new PresetMonitorState(mi.StableId, item.Checked));
                if (item.Checked) checkedCount++;
            }

            if (checkedCount == 0 && _listMonitors.Items.Count > 0)
            {
                MessageBox.Show(this, "Check at least one display to be ON in this preset.", "At Least One Display Required", MessageBoxButtons.OK, MessageBoxIcon.Information);
                return;
            }

            _editing.Name = name;
            _editing.Monitors = states;
            _editing.IncludeInCycle = _chkIncludeInCycle.Checked;
            _editing.DisableUnlisted = _chkDisableUnlisted.Checked;
            _editing.HotkeyModifiers = _pendingMods;
            _editing.HotkeyVirtualKey = _pendingVk;

            PrimaryItem pri = _cmbPrimary.SelectedItem as PrimaryItem;
            _editing.PrimaryStableId = (pri != null) ? pri.StableId : "";

            ResultPreset = _editing;
            DialogResult = DialogResult.OK;
            Close();
        }
    }
}
