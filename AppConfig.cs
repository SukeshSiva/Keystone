using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using System.Xml.Serialization;
using Microsoft.Win32;

namespace MonitorToggle
{
    [Serializable]
    public class SavedMonitorProfile
    {
        public string StableId { get; set; }
        public string FriendlyName { get; set; }
        public string CustomLabel { get; set; }
        public string ConnectionType { get; set; }
        public uint SourceId { get; set; }
        public int Width { get; set; }
        public int Height { get; set; }
        public int PosX { get; set; }
        public int PosY { get; set; }
        public bool WasPrimary { get; set; }
        public uint Rotation { get; set; }
        public uint Scaling { get; set; }
        public uint RefreshNum { get; set; }
        public uint RefreshDen { get; set; }
        public uint ScanLineOrdering { get; set; }
        public string RawSourceModeBase64 { get; set; }
        public string RawTargetModeBase64 { get; set; }
        public DateTime LastSeenUtc { get; set; }

        public SavedMonitorProfile()
        {
            StableId = "";
            FriendlyName = "";
            CustomLabel = "";
            ConnectionType = "Display";
            RawSourceModeBase64 = "";
            RawTargetModeBase64 = "";
            LastSeenUtc = DateTime.UtcNow;
        }
    }

    [Serializable]
    public class PresetMonitorState
    {
        public string StableId { get; set; }
        public bool Enabled { get; set; }

        public PresetMonitorState()
        {
            StableId = "";
            Enabled = true;
        }

        public PresetMonitorState(string stableId, bool enabled)
        {
            StableId = stableId ?? "";
            Enabled = enabled;
        }
    }

    [Serializable]
    public class DisplayPreset
    {
        public string Id { get; set; }
        public string Name { get; set; }
        public bool IncludeInCycle { get; set; }
        public bool DisableUnlisted { get; set; }
        public string PrimaryStableId { get; set; }
        public uint HotkeyModifiers { get; set; }
        public uint HotkeyVirtualKey { get; set; }
        public List<PresetMonitorState> Monitors { get; set; }

        public DisplayPreset()
        {
            Id = Guid.NewGuid().ToString("N");
            Name = "New Preset";
            IncludeInCycle = true;
            DisableUnlisted = false;
            PrimaryStableId = "";
            HotkeyModifiers = 0;
            HotkeyVirtualKey = 0;
            Monitors = new List<PresetMonitorState>();
        }

        public DisplayPreset Clone()
        {
            DisplayPreset copy = new DisplayPreset();
            copy.Id = Id;
            copy.Name = Name;
            copy.IncludeInCycle = IncludeInCycle;
            copy.DisableUnlisted = DisableUnlisted;
            copy.PrimaryStableId = PrimaryStableId;
            copy.HotkeyModifiers = HotkeyModifiers;
            copy.HotkeyVirtualKey = HotkeyVirtualKey;
            copy.Monitors = new List<PresetMonitorState>();
            if (Monitors != null)
            {
                for (int i = 0; i < Monitors.Count; i++)
                {
                    copy.Monitors.Add(new PresetMonitorState(Monitors[i].StableId, Monitors[i].Enabled));
                }
            }
            return copy;
        }

        public PresetMonitorState FindMonitorState(string stableId)
        {
            if (string.IsNullOrEmpty(stableId) || Monitors == null) return null;
            for (int i = 0; i < Monitors.Count; i++)
            {
                if (string.Equals(Monitors[i].StableId, stableId, StringComparison.OrdinalIgnoreCase))
                {
                    return Monitors[i];
                }
            }
            return null;
        }

        public void SetMonitorState(string stableId, bool enabled)
        {
            if (string.IsNullOrEmpty(stableId)) return;
            if (Monitors == null) Monitors = new List<PresetMonitorState>();
            PresetMonitorState existing = FindMonitorState(stableId);
            if (existing != null)
            {
                existing.Enabled = enabled;
            }
            else
            {
                Monitors.Add(new PresetMonitorState(stableId, enabled));
            }
        }

        public string BuildCountsSummary()
        {
            int onCount = 0;
            int offCount = 0;
            if (Monitors != null)
            {
                for (int i = 0; i < Monitors.Count; i++)
                {
                    if (Monitors[i].Enabled) onCount++;
                    else offCount++;
                }
            }
            if (onCount == 0 && offCount == 0) return "Empty";
            if (offCount == 0) return onCount + " ON";
            return onCount + " ON, " + offCount + " OFF";
        }
    }

    [Serializable]
    public class AppShortcut
    {
        public string Id { get; set; }
        public string Name { get; set; }
        public string Target { get; set; }
        public string Arguments { get; set; }
        public bool FocusIfRunning { get; set; }
        public uint HotkeyModifiers { get; set; }
        public uint HotkeyVirtualKey { get; set; }

        public AppShortcut()
        {
            Id = Guid.NewGuid().ToString("N");
            Name = "";
            Target = "";
            Arguments = "";
            FocusIfRunning = true;
            HotkeyModifiers = 0;
            HotkeyVirtualKey = 0;
        }

        public AppShortcut Clone()
        {
            return new AppShortcut
            {
                Id = Id,
                Name = Name,
                Target = Target,
                Arguments = Arguments,
                FocusIfRunning = FocusIfRunning,
                HotkeyModifiers = HotkeyModifiers,
                HotkeyVirtualKey = HotkeyVirtualKey
            };
        }
    }

    [Serializable]
    public class AppConfig
    {
        public const string RunRegistryPath = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
        public const string RunRegistryValueName = "Keystone";

        [DllImport("user32.dll")]
        private static extern short GetAsyncKeyState(int vKey);

        // Quick-toggle hotkey (kept under original property names for v1 config compatibility)
        public uint HotkeyModifiers { get; set; }
        public uint HotkeyVirtualKey { get; set; }

        // Preset cycle hotkey
        public uint CycleHotkeyModifiers { get; set; }
        public uint CycleHotkeyVirtualKey { get; set; }

        public List<string> SelectedMonitorIds { get; set; }
        public List<SavedMonitorProfile> SavedMonitors { get; set; }
        public List<DisplayPreset> Presets { get; set; }

        // Startup & automation
        public string StartupPresetId { get; set; }
        public string LastAppliedPresetId { get; set; }
        public bool DisconnectSelectedOnLaunch { get; set; }
        public bool ShowNotifications { get; set; }
        public bool HasShownTrayHint { get; set; }

        // Hyper Key (CapsLock: tap = Caps Lock / Esc / None, hold = customizable chord)
        public bool HyperKeyEnabled { get; set; }
        public int HyperKeyTapTimeoutMs { get; set; }
        public bool HyperKeyPauseInFullscreen { get; set; }
        public bool HyperKeyModCtrl { get; set; }
        public bool HyperKeyModAlt { get; set; }
        public bool HyperKeyModShift { get; set; }
        public bool HyperKeyModWin { get; set; }
        public string HyperKeyTapAction { get; set; }
        public List<string> HyperKeyExcludedApps { get; set; }

        // Window geometry persistence
        public int WindowWidth { get; set; }
        public int WindowHeight { get; set; }

        // App Launcher shortcuts
        public List<AppShortcut> AppShortcuts { get; set; }

        // Keep Awake / Caffeinate
        public bool KeepAwakeAlwaysOn { get; set; }
        public bool KeepAwakeKeepScreenOn { get; set; }

        public AppConfig()
        {
            HotkeyModifiers = 0;
            HotkeyVirtualKey = 0;
            CycleHotkeyModifiers = 0;
            CycleHotkeyVirtualKey = 0;
            SelectedMonitorIds = new List<string>();
            SavedMonitors = new List<SavedMonitorProfile>();
            Presets = new List<DisplayPreset>();
            AppShortcuts = new List<AppShortcut>();
            StartupPresetId = "";
            LastAppliedPresetId = "";
            DisconnectSelectedOnLaunch = false;
            ShowNotifications = true;
            HasShownTrayHint = false;
            HyperKeyEnabled = true;
            HyperKeyTapTimeoutMs = 200;
            HyperKeyPauseInFullscreen = true;
            HyperKeyModCtrl = true;
            HyperKeyModAlt = true;
            HyperKeyModShift = true;
            HyperKeyModWin = true;
            HyperKeyTapAction = "CapsLock";
            HyperKeyExcludedApps = new List<string>();
            WindowWidth = 980;
            WindowHeight = 680;
            KeepAwakeAlwaysOn = false;
            KeepAwakeKeepScreenOn = true;
        }

        public string FormatHyperChord()
        {
            List<string> parts = new List<string>();
            if (HyperKeyModCtrl) parts.Add("Ctrl");
            if (HyperKeyModAlt) parts.Add("Alt");
            if (HyperKeyModShift) parts.Add("Shift");
            if (HyperKeyModWin) parts.Add("Win");
            return parts.Count == 0 ? "None" : string.Join(" + ", parts.ToArray());
        }

        public static string GetConfigDirectory()
        {
            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            if (string.IsNullOrEmpty(appData))
            {
                appData = Environment.GetEnvironmentVariable("APPDATA");
            }
            if (string.IsNullOrEmpty(appData))
            {
                appData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            }
            if (!string.IsNullOrEmpty(appData))
            {
                return Path.Combine(appData, "Keystone");
            }
            return Path.GetDirectoryName(Application.ExecutablePath);
        }

        public static string GetLegacyConfigPath()
        {
            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            if (string.IsNullOrEmpty(appData)) appData = Environment.GetEnvironmentVariable("APPDATA");
            if (string.IsNullOrEmpty(appData)) return "";
            return Path.Combine(Path.Combine(appData, "MonitorToggle"), "config.xml");
        }

        public static string GetConfigPath()
        {
            return Path.Combine(GetConfigDirectory(), "config.xml");
        }

        public static AppConfig Load(out bool isFirstRun)
        {
            string path = GetConfigPath();
            bool migrated = false;
            if (!File.Exists(path))
            {
                string legacy = GetLegacyConfigPath();
                if (!string.IsNullOrEmpty(legacy) && File.Exists(legacy))
                {
                    path = legacy;
                    migrated = true;
                }
            }

            isFirstRun = !File.Exists(path);
            if (isFirstRun)
            {
                AppConfig fresh = new AppConfig();
                fresh.HyperKeyExcludedApps.Add("VALORANT-Win64-Shipping.exe");
                return fresh;
            }

            try
            {
                XmlSerializer ser = new XmlSerializer(typeof(AppConfig));
                using (FileStream fs = File.OpenRead(path))
                {
                    AppConfig cfg = (AppConfig)ser.Deserialize(fs);
                    if (cfg.SelectedMonitorIds == null) cfg.SelectedMonitorIds = new List<string>();
                    if (cfg.SavedMonitors == null) cfg.SavedMonitors = new List<SavedMonitorProfile>();
                    if (cfg.Presets == null) cfg.Presets = new List<DisplayPreset>();
                    if (cfg.AppShortcuts == null) cfg.AppShortcuts = new List<AppShortcut>();
                    if (cfg.StartupPresetId == null) cfg.StartupPresetId = "";
                    if (cfg.LastAppliedPresetId == null) cfg.LastAppliedPresetId = "";
                    if (cfg.HyperKeyTapTimeoutMs < 80 || cfg.HyperKeyTapTimeoutMs > 800) cfg.HyperKeyTapTimeoutMs = 200;
                    if (string.IsNullOrEmpty(cfg.HyperKeyTapAction)) cfg.HyperKeyTapAction = "CapsLock";
                    if (!cfg.HyperKeyModCtrl && !cfg.HyperKeyModAlt && !cfg.HyperKeyModShift && !cfg.HyperKeyModWin)
                    {
                        cfg.HyperKeyModCtrl = true;
                        cfg.HyperKeyModAlt = true;
                        cfg.HyperKeyModShift = true;
                        cfg.HyperKeyModWin = true;
                    }
                    if (cfg.WindowWidth < 760) cfg.WindowWidth = 900;
                    if (cfg.WindowHeight < 560) cfg.WindowHeight = 620;
                    if (cfg.HyperKeyExcludedApps == null)
                    {
                        cfg.HyperKeyExcludedApps = new List<string>();
                    }
                    else
                    {
                        HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                        List<string> dedup = new List<string>();
                        for (int i = 0; i < cfg.HyperKeyExcludedApps.Count; i++)
                        {
                            string item = (cfg.HyperKeyExcludedApps[i] ?? "").Trim();
                            if (item.Length > 0 && seen.Add(item)) dedup.Add(item);
                        }
                        cfg.HyperKeyExcludedApps = dedup;
                    }
                    if (migrated)
                    {
                        cfg.HyperKeyEnabled = true;
                        cfg.HyperKeyPauseInFullscreen = true;
                        cfg.HyperKeyModCtrl = true;
                        cfg.HyperKeyModAlt = true;
                        cfg.HyperKeyModShift = true;
                        cfg.HyperKeyModWin = true;
                        cfg.HyperKeyTapAction = "CapsLock";
                        if (cfg.HyperKeyExcludedApps.Count == 0)
                        {
                            cfg.HyperKeyExcludedApps.Add("VALORANT-Win64-Shipping.exe");
                        }
                        try { cfg.Save(); } catch { }
                    }
                    return cfg;
                }
            }
            catch
            {
                isFirstRun = true;
                return new AppConfig();
            }
        }

        public void Save()
        {
            SaveTo(GetConfigPath());
        }

        public void SaveTo(string path)
        {
            string dir = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(dir) && !Directory.Exists(dir))
            {
                Directory.CreateDirectory(dir);
            }

            string tempPath = path + ".tmp";
            XmlSerializer ser = new XmlSerializer(typeof(AppConfig));
            using (FileStream fs = File.Create(tempPath))
            {
                ser.Serialize(fs, this);
            }

            if (File.Exists(path))
            {
                File.Replace(tempPath, path, null);
            }
            else
            {
                File.Move(tempPath, path);
            }
        }

        public SavedMonitorProfile FindProfile(string stableId)
        {
            if (string.IsNullOrEmpty(stableId) || SavedMonitors == null) return null;
            for (int i = 0; i < SavedMonitors.Count; i++)
            {
                if (string.Equals(SavedMonitors[i].StableId, stableId, StringComparison.OrdinalIgnoreCase))
                {
                    return SavedMonitors[i];
                }
            }
            return null;
        }

        public void UpsertProfile(SavedMonitorProfile profile)
        {
            if (profile == null || string.IsNullOrEmpty(profile.StableId)) return;
            SavedMonitorProfile existing = FindProfile(profile.StableId);
            if (existing != null)
            {
                // Preserve user-assigned custom label (e.g. "Gaming TV") when hardware data refreshes
                if (string.IsNullOrEmpty(profile.CustomLabel) && !string.IsNullOrEmpty(existing.CustomLabel))
                {
                    profile.CustomLabel = existing.CustomLabel;
                }
                int idx = SavedMonitors.IndexOf(existing);
                SavedMonitors[idx] = profile;
            }
            else
            {
                SavedMonitors.Add(profile);
            }
        }

        public string GetDisplayLabel(string stableId, string fallbackFriendlyName)
        {
            SavedMonitorProfile p = FindProfile(stableId);
            if (p != null)
            {
                if (!string.IsNullOrEmpty(p.CustomLabel)) return p.CustomLabel;
                if (!string.IsNullOrEmpty(p.FriendlyName)) return p.FriendlyName;
            }
            return string.IsNullOrEmpty(fallbackFriendlyName) ? "Display" : fallbackFriendlyName;
        }

        public void SetCustomLabel(string stableId, string friendlyFallback, string label)
        {
            if (string.IsNullOrEmpty(stableId)) return;
            SavedMonitorProfile existing = FindProfile(stableId);
            if (existing == null)
            {
                existing = new SavedMonitorProfile();
                existing.StableId = stableId;
                existing.FriendlyName = friendlyFallback ?? "";
                SavedMonitors.Add(existing);
            }
            existing.CustomLabel = (label ?? "").Trim();
        }

        public DisplayPreset FindPresetById(string id)
        {
            if (string.IsNullOrEmpty(id) || Presets == null) return null;
            for (int i = 0; i < Presets.Count; i++)
            {
                if (string.Equals(Presets[i].Id, id, StringComparison.OrdinalIgnoreCase))
                {
                    return Presets[i];
                }
            }
            return null;
        }

        public DisplayPreset FindPresetByIdOrName(string query)
        {
            if (string.IsNullOrEmpty(query) || Presets == null) return null;
            string trimmed = query.Trim();
            DisplayPreset byId = FindPresetById(trimmed);
            if (byId != null) return byId;
            for (int i = 0; i < Presets.Count; i++)
            {
                if (string.Equals(Presets[i].Name, trimmed, StringComparison.OrdinalIgnoreCase))
                {
                    return Presets[i];
                }
            }
            return null;
        }

        public void UpsertPreset(DisplayPreset preset)
        {
            if (preset == null) return;
            if (string.IsNullOrEmpty(preset.Id)) preset.Id = Guid.NewGuid().ToString("N");
            if (Presets == null) Presets = new List<DisplayPreset>();
            DisplayPreset existing = FindPresetById(preset.Id);
            if (existing != null)
            {
                int idx = Presets.IndexOf(existing);
                Presets[idx] = preset;
            }
            else
            {
                Presets.Add(preset);
            }
        }

        public AppShortcut FindAppShortcutByIdOrName(string query)
        {
            if (string.IsNullOrEmpty(query) || AppShortcuts == null) return null;
            string q = query.Trim();
            for (int i = 0; i < AppShortcuts.Count; i++)
            {
                if (string.Equals(AppShortcuts[i].Id, q, StringComparison.OrdinalIgnoreCase)) return AppShortcuts[i];
            }
            for (int i = 0; i < AppShortcuts.Count; i++)
            {
                if (string.Equals(AppShortcuts[i].Name, q, StringComparison.OrdinalIgnoreCase)) return AppShortcuts[i];
            }
            return null;
        }

        public void UpsertAppShortcut(AppShortcut item)
        {
            if (item == null) return;
            if (string.IsNullOrEmpty(item.Id)) item.Id = Guid.NewGuid().ToString("N");
            if (AppShortcuts == null) AppShortcuts = new List<AppShortcut>();
            for (int i = 0; i < AppShortcuts.Count; i++)
            {
                if (string.Equals(AppShortcuts[i].Id, item.Id, StringComparison.OrdinalIgnoreCase))
                {
                    AppShortcuts[i] = item;
                    return;
                }
            }
            AppShortcuts.Add(item);
        }

        public void DeleteAppShortcut(string id)
        {
            if (string.IsNullOrEmpty(id) || AppShortcuts == null) return;
            for (int i = AppShortcuts.Count - 1; i >= 0; i--)
            {
                if (string.Equals(AppShortcuts[i].Id, id, StringComparison.OrdinalIgnoreCase))
                    AppShortcuts.RemoveAt(i);
            }
        }

        public void DeletePreset(string id)
        {
            if (string.IsNullOrEmpty(id) || Presets == null) return;
            for (int i = Presets.Count - 1; i >= 0; i--)
            {
                if (string.Equals(Presets[i].Id, id, StringComparison.OrdinalIgnoreCase))
                {
                    Presets.RemoveAt(i);
                }
            }
            if (string.Equals(StartupPresetId, id, StringComparison.OrdinalIgnoreCase))
            {
                StartupPresetId = "";
            }
            if (string.Equals(LastAppliedPresetId, id, StringComparison.OrdinalIgnoreCase))
            {
                LastAppliedPresetId = "";
            }
        }

        public List<DisplayPreset> GetCyclePresets()
        {
            List<DisplayPreset> list = new List<DisplayPreset>();
            if (Presets == null) return list;
            for (int i = 0; i < Presets.Count; i++)
            {
                if (Presets[i].IncludeInCycle) list.Add(Presets[i]);
            }
            return list;
        }

        public bool IsSelected(string stableId)
        {
            if (string.IsNullOrEmpty(stableId) || SelectedMonitorIds == null) return false;
            for (int i = 0; i < SelectedMonitorIds.Count; i++)
            {
                if (string.Equals(SelectedMonitorIds[i], stableId, StringComparison.OrdinalIgnoreCase))
                {
                    return true;
                }
            }
            return false;
        }

        public void SetSelected(string stableId, bool selected)
        {
            if (string.IsNullOrEmpty(stableId)) return;
            if (SelectedMonitorIds == null) SelectedMonitorIds = new List<string>();

            for (int i = SelectedMonitorIds.Count - 1; i >= 0; i--)
            {
                if (string.Equals(SelectedMonitorIds[i], stableId, StringComparison.OrdinalIgnoreCase))
                {
                    if (!selected) SelectedMonitorIds.RemoveAt(i);
                    else return;
                }
            }

            if (selected)
            {
                SelectedMonitorIds.Add(stableId);
            }
        }

        public void ForgetMonitor(string stableId)
        {
            SetSelected(stableId, false);
            for (int i = SavedMonitors.Count - 1; i >= 0; i--)
            {
                if (string.Equals(SavedMonitors[i].StableId, stableId, StringComparison.OrdinalIgnoreCase))
                {
                    SavedMonitors.RemoveAt(i);
                }
            }
            if (Presets != null)
            {
                for (int p = 0; p < Presets.Count; p++)
                {
                    DisplayPreset preset = Presets[p];
                    if (preset.Monitors != null)
                    {
                        for (int m = preset.Monitors.Count - 1; m >= 0; m--)
                        {
                            if (string.Equals(preset.Monitors[m].StableId, stableId, StringComparison.OrdinalIgnoreCase))
                            {
                                preset.Monitors.RemoveAt(m);
                            }
                        }
                    }
                    if (string.Equals(preset.PrimaryStableId, stableId, StringComparison.OrdinalIgnoreCase))
                    {
                        preset.PrimaryStableId = "";
                    }
                }
            }
        }

        public static bool IsStartWithWindowsEnabled()
        {
            try
            {
                using (RegistryKey key = Registry.CurrentUser.OpenSubKey(RunRegistryPath, false))
                {
                    if (key == null) return false;
                    object val = key.GetValue(RunRegistryValueName);
                    return val != null && !string.IsNullOrEmpty(val.ToString());
                }
            }
            catch
            {
                return false;
            }
        }

        public static bool SetStartWithWindows(bool enable, string executablePath)
        {
            try
            {
                using (RegistryKey key = Registry.CurrentUser.OpenSubKey(RunRegistryPath, true))
                {
                    if (key == null) return false;
                    if (enable)
                    {
                        string command = "\"" + executablePath + "\" --tray";
                        key.SetValue(RunRegistryValueName, command, RegistryValueKind.String);
                    }
                    else
                    {
                        key.DeleteValue(RunRegistryValueName, false);
                    }
                    return true;
                }
            }
            catch
            {
                return false;
            }
        }

        public static uint ReadCurrentModifiers(Keys keyData)
        {
            uint mods = 0;
            if ((keyData & Keys.Control) != 0 || (GetAsyncKeyState(0x11) & 0x8000) != 0) mods |= 0x0002;
            if ((keyData & Keys.Alt) != 0 || (GetAsyncKeyState(0x12) & 0x8000) != 0) mods |= 0x0001;
            if ((keyData & Keys.Shift) != 0 || (GetAsyncKeyState(0x10) & 0x8000) != 0) mods |= 0x0004;
            if ((GetAsyncKeyState(0x5B) & 0x8000) != 0 || (GetAsyncKeyState(0x5C) & 0x8000) != 0) mods |= 0x0008;
            return mods;
        }

        public static string FormatHotkey(uint modifiers, uint vk)
        {
            if (vk == 0) return "Not set";
            List<string> parts = new List<string>();
            if ((modifiers & 0x0002) != 0) parts.Add("Ctrl");
            if ((modifiers & 0x0001) != 0) parts.Add("Alt");
            if ((modifiers & 0x0004) != 0) parts.Add("Shift");
            if ((modifiers & 0x0008) != 0) parts.Add("Win");
            parts.Add(FormatVirtualKey((Keys)vk));
            return string.Join(" + ", parts.ToArray());
        }

        public static string FormatVirtualKey(Keys key)
        {
            switch (key)
            {
                case Keys.Pause: return "Pause";
                case Keys.Scroll: return "ScrollLock";
                case Keys.PrintScreen: return "PrintScreen";
                case Keys.Insert: return "Insert";
                case Keys.Delete: return "Delete";
                case Keys.Home: return "Home";
                case Keys.End: return "End";
                case Keys.PageUp: return "PageUp";
                case Keys.PageDown: return "PageDown";
                case Keys.Capital: return "CapsLock";
                case Keys.Back: return "Backspace";
                case Keys.Return: return "Enter";
                case Keys.Space: return "Space";
                case Keys.Oemtilde: return "`";
                case Keys.OemMinus: return "-";
                case Keys.Oemplus: return "=";
                case Keys.OemOpenBrackets: return "[";
                case Keys.OemCloseBrackets: return "]";
                case Keys.OemPipe: return "\\";
                case Keys.OemSemicolon: return ";";
                case Keys.OemQuotes: return "'";
                case Keys.Oemcomma: return ",";
                case Keys.OemPeriod: return ".";
                case Keys.OemQuestion: return "/";
                case Keys.Multiply: return "Num *";
                case Keys.Add: return "Num +";
                case Keys.Subtract: return "Num -";
                case Keys.Decimal: return "Num .";
                case Keys.Divide: return "Num /";
                case Keys.NumPad0: return "Num 0";
                case Keys.NumPad1: return "Num 1";
                case Keys.NumPad2: return "Num 2";
                case Keys.NumPad3: return "Num 3";
                case Keys.NumPad4: return "Num 4";
                case Keys.NumPad5: return "Num 5";
                case Keys.NumPad6: return "Num 6";
                case Keys.NumPad7: return "Num 7";
                case Keys.NumPad8: return "Num 8";
                case Keys.NumPad9: return "Num 9";
            }

            if (key >= Keys.D0 && key <= Keys.D9)
            {
                return ((int)(key - Keys.D0)).ToString();
            }
            return key.ToString();
        }

        public static bool IsModifierKey(Keys key)
        {
            return key == Keys.ControlKey || key == Keys.LControlKey || key == Keys.RControlKey
                || key == Keys.Menu || key == Keys.LMenu || key == Keys.RMenu
                || key == Keys.ShiftKey || key == Keys.LShiftKey || key == Keys.RShiftKey
                || key == Keys.LWin || key == Keys.RWin;
        }

        public static bool IsPlainTypingKey(uint modifiers, Keys key)
        {
            if (modifiers != 0) return false;
            if (key >= Keys.A && key <= Keys.Z) return true;
            if (key >= Keys.D0 && key <= Keys.D9) return true;
            if (key == Keys.Space || key == Keys.Return || key == Keys.Back || key == Keys.Tab) return true;
            if (key == Keys.OemMinus || key == Keys.Oemplus || key == Keys.OemOpenBrackets
                || key == Keys.OemCloseBrackets || key == Keys.OemPipe || key == Keys.OemSemicolon
                || key == Keys.OemQuotes || key == Keys.Oemcomma || key == Keys.OemPeriod
                || key == Keys.OemQuestion || key == Keys.Oemtilde) return true;
            return false;
        }
    }
}
