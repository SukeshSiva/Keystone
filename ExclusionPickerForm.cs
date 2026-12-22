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
    public class ExclusionPickerForm : Form
    {
        private class ProcRow
        {
            public string ExeName;
            public string Title;
            public int Pid;
            public bool HasWindow;
            public string FullPath;
            public string IconKey;
        }

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool QueryFullProcessImageName(IntPtr hProcess, int dwFlags, StringBuilder lpExeName, ref int lpdwSize);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr hObject);

        private readonly HashSet<string> _alreadyExcluded;
        private readonly List<ProcRow> _allRows = new List<ProcRow>();
        private ImageList _icons;
        private TextBox _txtSearch;
        private CheckBox _chkShowAll;
        private ListView _list;
        private Label _lblCount;
        private Button _btnAdd;

        public List<string> SelectedExes { get; private set; }

        public ExclusionPickerForm(IEnumerable<string> alreadyExcluded)
        {
            SelectedExes = new List<string>();
            _alreadyExcluded = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            if (alreadyExcluded != null)
            {
                foreach (string s in alreadyExcluded) _alreadyExcluded.Add(HyperKeyEngine.NormalizeExeName(s));
            }

            Text = "Add Running Process to Exclusions";
            Font = Theme.FontBody;
            BackColor = Theme.WindowBg;
            ForeColor = Theme.TextPrimary;
            FormBorderStyle = FormBorderStyle.Sizable;
            MinimumSize = new Size(560, 420);
            Size = new Size(680, 500);
            StartPosition = FormStartPosition.CenterParent;
            Icon = Theme.CreateKeystoneIcon(32, false);

            _icons = new ImageList();
            _icons.ImageSize = new Size(16, 16);
            _icons.ColorDepth = ColorDepth.Depth32Bit;

            BuildUi();
            Load += delegate { Theme.ApplyDarkTitleBar(this); Theme.ApplyDarkScrollbars(_list); Theme.SetPlaceholder(_txtSearch, "Search window title or .exe name..."); ScanProcesses(); ApplyFilter(); _txtSearch.Focus(); };
        }

        private void BuildUi()
        {
            TableLayoutPanel root = new TableLayoutPanel();
            root.Dock = DockStyle.Fill;
            root.Padding = new Padding(18, 16, 18, 16);
            root.ColumnCount = 1;
            root.RowCount = 4;
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            root.RowStyles.Add(new RowStyle(SizeType.Percent, 100f));
            root.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            Controls.Add(root);

            // Header
            Panel hdr = new Panel();
            hdr.Dock = DockStyle.Top;
            hdr.Height = 46;
            Label lblTitle = Theme.CreateLabel("Exclude Running Apps & Processes", Theme.FontCardTitle, Theme.TextPrimary);
            lblTitle.Location = new Point(0, 0);
            hdr.Controls.Add(lblTitle);
            Label lblSub = Theme.CreateLabel("Multi-select any open window or background process (Ctrl/Shift+Click) to pass CapsLock untouched.", Theme.FontSmall, Theme.TextSecondary);
            lblSub.Location = new Point(0, 22);
            hdr.Controls.Add(lblSub);
            root.Controls.Add(hdr, 0, 0);

            // Search + toggle bar
            TableLayoutPanel bar = new TableLayoutPanel();
            bar.Dock = DockStyle.Top;
            bar.AutoSize = true;
            bar.Margin = new Padding(0, 4, 0, 10);
            bar.ColumnCount = 3;
            bar.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            bar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            bar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            Panel searchWrap = Theme.CreateCard(new Padding(10, 6, 10, 6));
            ((RoundedCardPanel)searchWrap).FillColor = Theme.InputBg;
            ((RoundedCardPanel)searchWrap).CornerRadius = 7f;
            searchWrap.Dock = DockStyle.Fill;
            searchWrap.Height = 34;
            searchWrap.Margin = new Padding(0, 0, 10, 0);
            _txtSearch = new TextBox();
            _txtSearch.Dock = DockStyle.Fill;
            _txtSearch.BorderStyle = BorderStyle.None;
            _txtSearch.BackColor = Theme.InputBg;
            _txtSearch.ForeColor = Theme.TextPrimary;
            _txtSearch.Font = Theme.FontBody;
            _txtSearch.TextChanged += delegate { ApplyFilter(); };
            searchWrap.Controls.Add(_txtSearch);
            bar.Controls.Add(searchWrap, 0, 0);

            _chkShowAll = Theme.CreateCheck("Show all processes");
            _chkShowAll.Anchor = AnchorStyles.Left;
            _chkShowAll.Margin = new Padding(4, 6, 12, 0);
            _chkShowAll.CheckedChanged += delegate { ApplyFilter(); };
            bar.Controls.Add(_chkShowAll, 1, 0);

            Button btnRefresh = Theme.CreateButton("Refresh", false);
            btnRefresh.Margin = new Padding(0, 1, 0, 0);
            btnRefresh.Click += delegate { ScanProcesses(); ApplyFilter(); };
            bar.Controls.Add(btnRefresh, 2, 0);
            root.Controls.Add(bar, 0, 1);

            // List container
            RoundedCardPanel listCard = new RoundedCardPanel();
            listCard.Dock = DockStyle.Fill;
            listCard.Padding = new Padding(1);
            listCard.CornerRadius = 8f;

            _list = new ListView();
            _list.Dock = DockStyle.Fill;
            _list.View = View.Details;
            _list.FullRowSelect = true;
            _list.MultiSelect = true;
            _list.BorderStyle = BorderStyle.None;
            _list.BackColor = Theme.CardBg;
            _list.ForeColor = Theme.TextPrimary;
            _list.HeaderStyle = ColumnHeaderStyle.Nonclickable;
            _list.SmallImageList = _icons;
            _list.OwnerDraw = true;
            _list.Columns.Add("Executable", 230);
            _list.Columns.Add("Window Title / Status", 310);
            _list.Columns.Add("PID", 70);
            _list.DrawColumnHeader += List_DrawColumnHeader;
            _list.DrawItem += delegate { };
            _list.DrawSubItem += List_DrawSubItem;
            _list.SelectedIndexChanged += delegate { _btnAdd.Enabled = _list.SelectedItems.Count > 0; _btnAdd.Text = _list.SelectedItems.Count > 1 ? ("Add " + _list.SelectedItems.Count + " Selected") : "Add Selected"; };
            _list.DoubleClick += delegate { AcceptSelection(); };
            _list.Resize += delegate { ResizeColumns(); };
            listCard.Controls.Add(_list);
            root.Controls.Add(listCard, 0, 2);

            // Footer
            TableLayoutPanel footer = new TableLayoutPanel();
            footer.Dock = DockStyle.Bottom;
            footer.AutoSize = true;
            footer.Margin = new Padding(0, 12, 0, 0);
            footer.ColumnCount = 3;
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f));
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));

            _lblCount = Theme.CreateLabel("0 processes", Theme.FontSmall, Theme.TextMuted);
            _lblCount.Anchor = AnchorStyles.Left;
            footer.Controls.Add(_lblCount, 0, 0);

            Button btnCancel = Theme.CreateButton("Cancel", false);
            btnCancel.Margin = new Padding(0, 0, 8, 0);
            btnCancel.DialogResult = DialogResult.Cancel;
            footer.Controls.Add(btnCancel, 1, 0);

            _btnAdd = Theme.CreateButton("Add Selected", true);
            _btnAdd.Enabled = false;
            _btnAdd.Click += delegate { AcceptSelection(); };
            footer.Controls.Add(_btnAdd, 2, 0);
            root.Controls.Add(footer, 0, 3);

            AcceptButton = _btnAdd;
            CancelButton = btnCancel;
        }

        private void ResizeColumns()
        {
            if (_list == null || _list.Columns.Count < 3) return;
            int w = _list.ClientSize.Width;
            int pidW = 70;
            int exeW = Math.Max(190, (int)(w * 0.36));
            int titleW = Math.Max(140, w - exeW - pidW - 4);
            _list.Columns[0].Width = exeW;
            _list.Columns[1].Width = titleW;
            _list.Columns[2].Width = pidW;
        }

        private void List_DrawColumnHeader(object sender, DrawListViewColumnHeaderEventArgs e)
        {
            using (SolidBrush b = new SolidBrush(Theme.SidebarBg))
                e.Graphics.FillRectangle(b, e.Bounds);
            using (Pen p = new Pen(Theme.Border))
                e.Graphics.DrawLine(p, e.Bounds.Left, e.Bounds.Bottom - 1, e.Bounds.Right, e.Bounds.Bottom - 1);
            Rectangle tr = new Rectangle(e.Bounds.X + 8, e.Bounds.Y, e.Bounds.Width - 12, e.Bounds.Height);
            TextRenderer.DrawText(e.Graphics, e.Header.Text, Theme.FontSmall, tr, Theme.TextSecondary, TextFormatFlags.VerticalCenter | TextFormatFlags.Left);
        }

        private void List_DrawSubItem(object sender, DrawListViewSubItemEventArgs e)
        {
            bool sel = e.Item.Selected;
            Color bg = sel ? Theme.AccentSoft : (e.ItemIndex % 2 == 0 ? Theme.CardBg : Color.FromArgb(21, 25, 35));
            using (SolidBrush b = new SolidBrush(bg))
                e.Graphics.FillRectangle(b, e.Bounds);

            int textX = e.Bounds.X + 8;
            if (e.ColumnIndex == 0 && e.Item.ImageKey != "" && _icons.Images.ContainsKey(e.Item.ImageKey))
            {
                int iy = e.Bounds.Y + (e.Bounds.Height - 16) / 2;
                e.Graphics.DrawImage(_icons.Images[e.Item.ImageKey], e.Bounds.X + 8, iy, 16, 16);
                textX = e.Bounds.X + 30;
            }
            Color fg = e.ColumnIndex == 0 ? Theme.TextPrimary : (e.ColumnIndex == 2 ? Theme.TextMuted : Theme.TextSecondary);
            Font f = e.ColumnIndex == 0 ? Theme.FontBodyBold : Theme.FontSmall;
            Rectangle tr = new Rectangle(textX, e.Bounds.Y, Math.Max(10, e.Bounds.Right - textX - 6), e.Bounds.Height);
            TextRenderer.DrawText(e.Graphics, e.SubItem.Text, f, tr, fg, TextFormatFlags.VerticalCenter | TextFormatFlags.Left | TextFormatFlags.EndEllipsis);
        }

        private void ScanProcesses()
        {
            _allRows.Clear();
            _icons.Images.Clear();
            string selfExe = Path.GetFileName(Application.ExecutablePath);
            HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            Process[] procs = Process.GetProcesses();
            for (int i = 0; i < procs.Length; i++)
            {
                Process p = procs[i];
                try
                {
                    if (p.Id <= 4) continue;
                    string exe = p.ProcessName + ".exe";
                    if (string.Equals(exe, selfExe, StringComparison.OrdinalIgnoreCase)) continue;
                    if (_alreadyExcluded.Contains(exe.ToLowerInvariant())) continue;

                    string title = (p.MainWindowTitle ?? "").Trim();
                    bool hasWin = p.MainWindowHandle != IntPtr.Zero && !string.IsNullOrEmpty(title);

                    string key = exe.ToLowerInvariant();
                    if (seen.Contains(key))
                    {
                        // Prefer keeping the row that has a visible window title
                        if (hasWin)
                        {
                            for (int r = 0; r < _allRows.Count; r++)
                            {
                                if (string.Equals(_allRows[r].ExeName, exe, StringComparison.OrdinalIgnoreCase) && !_allRows[r].HasWindow)
                                {
                                    _allRows[r].Title = title;
                                    _allRows[r].HasWindow = true;
                                    _allRows[r].Pid = p.Id;
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                    seen.Add(key);

                    string fullPath = TryGetProcessPath((uint)p.Id);
                    string iconKey = "";
                    if (!string.IsNullOrEmpty(fullPath) && File.Exists(fullPath))
                    {
                        try
                        {
                            Icon ic = Icon.ExtractAssociatedIcon(fullPath);
                            if (ic != null)
                            {
                                _icons.Images.Add(key, ic);
                                iconKey = key;
                            }
                        }
                        catch { }
                    }

                    _allRows.Add(new ProcRow
                    {
                        ExeName = exe,
                        Title = hasWin ? title : "(Background process)",
                        Pid = p.Id,
                        HasWindow = hasWin,
                        FullPath = fullPath,
                        IconKey = iconKey
                    });
                }
                catch { }
            }

            _allRows.Sort(delegate(ProcRow a, ProcRow b)
            {
                if (a.HasWindow != b.HasWindow) return a.HasWindow ? -1 : 1;
                return string.Compare(a.ExeName, b.ExeName, StringComparison.OrdinalIgnoreCase);
            });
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

        private void ApplyFilter()
        {
            string q = (_txtSearch.Text ?? "").Trim().ToLowerInvariant();
            bool showAll = _chkShowAll.Checked;

            _list.BeginUpdate();
            _list.Items.Clear();
            int count = 0;
            for (int i = 0; i < _allRows.Count; i++)
            {
                ProcRow r = _allRows[i];
                if (!showAll && !r.HasWindow) continue;
                if (q.Length > 0 &&
                    r.ExeName.ToLowerInvariant().IndexOf(q) < 0 &&
                    r.Title.ToLowerInvariant().IndexOf(q) < 0)
                {
                    continue;
                }
                ListViewItem it = new ListViewItem(r.ExeName);
                it.ImageKey = r.IconKey;
                it.SubItems.Add(r.Title);
                it.SubItems.Add(r.Pid.ToString());
                it.Tag = r.ExeName;
                _list.Items.Add(it);
                count++;
            }
            _list.EndUpdate();
            ResizeColumns();
            _lblCount.Text = count + " matching process" + (count == 1 ? "" : "es") + (showAll ? " (all)" : " (visible windows)");
            _btnAdd.Enabled = _list.SelectedItems.Count > 0;
            _btnAdd.Text = "Add Selected";
        }

        private void AcceptSelection()
        {
            SelectedExes.Clear();
            foreach (ListViewItem it in _list.SelectedItems)
            {
                string exe = it.Tag as string;
                if (!string.IsNullOrEmpty(exe)) SelectedExes.Add(exe);
            }
            if (SelectedExes.Count == 0) return;
            DialogResult = DialogResult.OK;
            Close();
        }
    }
}
