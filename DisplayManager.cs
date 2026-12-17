using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

namespace MonitorToggle
{
    public class MonitorInfo
    {
        public string StableId { get; set; }
        public string FriendlyName { get; set; }
        public string HardwareName { get; set; }
        public string ConnectionType { get; set; }
        public string GdiDeviceName { get; set; }
        public bool IsConnected { get; set; }
        public bool IsActive { get; set; }
        public bool IsPrimary { get; set; }
        public int Width { get; set; }
        public int Height { get; set; }
        public int PosX { get; set; }
        public int PosY { get; set; }
        public double RefreshHz { get; set; }
        public uint TargetId { get; set; }
        public uint SourceId { get; set; }
        public uint AdapterLowPart { get; set; }
        public int AdapterHighPart { get; set; }

        public string DisplaySummary
        {
            get
            {
                List<string> meta = new List<string>();
                if (!string.IsNullOrEmpty(ConnectionType)) meta.Add(ConnectionType);
                if (IsActive && Width > 0 && Height > 0)
                {
                    string res = Width + "\u00D7" + Height;
                    if (RefreshHz > 1) res += " @ " + Math.Round(RefreshHz) + "Hz";
                    meta.Add(res);
                }
                else if (!IsConnected && Width > 0 && Height > 0)
                {
                    meta.Add(Width + "\u00D7" + Height + " last");
                }
                if (IsActive && IsPrimary) meta.Add("Primary");

                string state;
                if (!IsConnected) state = "Offline";
                else if (IsActive) state = "ON";
                else state = "OFF";
                meta.Add(state);

                return FriendlyName + "  (" + string.Join(" \u00B7 ", meta.ToArray()) + ")";
            }
        }
    }

    public class DisplayActionResult
    {
        public bool Success { get; set; }
        public bool TurnedOn { get; set; }
        public bool TurnedOff { get; set; }
        public string Message { get; set; }
        public int Win32Error { get; set; }

        public static DisplayActionResult Ok(string msg, bool turnedOn, bool turnedOff)
        {
            DisplayActionResult r = new DisplayActionResult();
            r.Success = true;
            r.TurnedOn = turnedOn;
            r.TurnedOff = turnedOff;
            r.Message = msg;
            return r;
        }

        public static DisplayActionResult Fail(string msg, int err)
        {
            DisplayActionResult r = new DisplayActionResult();
            r.Success = false;
            r.Message = msg;
            r.Win32Error = err;
            return r;
        }
    }

    public static class DisplayManager
    {
        private const uint QDC_ALL_PATHS = 0x00000001;
        private const uint QDC_ONLY_ACTIVE_PATHS = 0x00000002;

        private const uint DISPLAYCONFIG_PATH_ACTIVE = 0x00000001;
        private const uint DISPLAYCONFIG_PATH_MODE_IDX_INVALID = 0xFFFFFFFF;

        private const uint DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE = 1;
        private const uint DISPLAYCONFIG_MODE_INFO_TYPE_TARGET = 2;

        private const uint DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME = 1;
        private const uint DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME = 2;

        private const uint SDC_TOPOLOGY_SUPPLIED = 0x00000010;
        private const uint SDC_USE_SUPPLIED_DISPLAY_CONFIG = 0x00000020;
        private const uint SDC_VALIDATE = 0x00000040;
        private const uint SDC_APPLY = 0x00000080;
        private const uint SDC_SAVE_TO_DATABASE = 0x00000200;
        private const uint SDC_ALLOW_CHANGES = 0x00000400;
        private const uint SDC_ALLOW_PATH_ORDER_CHANGES = 0x00002000;

        [StructLayout(LayoutKind.Sequential)]
        private struct LUID
        {
            public uint LowPart;
            public int HighPart;

            public bool SameAs(LUID other)
            {
                return LowPart == other.LowPart && HighPart == other.HighPart;
            }
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_RATIONAL
        {
            public uint Numerator;
            public uint Denominator;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_PATH_SOURCE_INFO
        {
            public LUID adapterId;
            public uint id;
            public uint modeInfoIdx;
            public uint statusFlags;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_PATH_TARGET_INFO
        {
            public LUID adapterId;
            public uint id;
            public uint modeInfoIdx;
            public uint outputTechnology;
            public uint rotation;
            public uint scaling;
            public DISPLAYCONFIG_RATIONAL refreshRate;
            public uint scanLineOrdering;
            public int targetAvailable;
            public uint statusFlags;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_PATH_INFO
        {
            public DISPLAYCONFIG_PATH_SOURCE_INFO sourceInfo;
            public DISPLAYCONFIG_PATH_TARGET_INFO targetInfo;
            public uint flags;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_MODE_INFO
        {
            public uint infoType;
            public uint id;
            public LUID adapterId;
            [MarshalAs(UnmanagedType.ByValArray, SizeConst = 48)]
            public byte[] data;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DISPLAYCONFIG_DEVICE_INFO_HEADER
        {
            public uint type;
            public uint size;
            public LUID adapterId;
            public uint id;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct DISPLAYCONFIG_TARGET_DEVICE_NAME
        {
            public DISPLAYCONFIG_DEVICE_INFO_HEADER header;
            public uint flags;
            public uint outputTechnology;
            public ushort edidManufactureId;
            public ushort edidProductCodeId;
            public uint connectorInstance;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)]
            public string monitorFriendlyDeviceName;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
            public string monitorDevicePath;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct DISPLAYCONFIG_SOURCE_DEVICE_NAME
        {
            public DISPLAYCONFIG_DEVICE_INFO_HEADER header;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
            public string viewGdiDeviceName;
        }

        [DllImport("user32.dll")]
        private static extern int GetDisplayConfigBufferSizes(
            uint flags,
            out uint numPathArrayElements,
            out uint numModeInfoArrayElements);

        [DllImport("user32.dll")]
        private static extern int QueryDisplayConfig(
            uint flags,
            ref uint numPathArrayElements,
            [Out] DISPLAYCONFIG_PATH_INFO[] pathArray,
            ref uint numModeInfoArrayElements,
            [Out] DISPLAYCONFIG_MODE_INFO[] modeInfoArray,
            IntPtr currentTopologyId);

        [DllImport("user32.dll")]
        private static extern int SetDisplayConfig(
            uint numPathArrayElements,
            [In] DISPLAYCONFIG_PATH_INFO[] pathArray,
            uint numModeInfoArrayElements,
            [In] DISPLAYCONFIG_MODE_INFO[] modeInfoArray,
            uint flags);

        [DllImport("user32.dll")]
        private static extern int DisplayConfigGetDeviceInfo(ref DISPLAYCONFIG_TARGET_DEVICE_NAME requestPacket);

        [DllImport("user32.dll")]
        private static extern int DisplayConfigGetDeviceInfo(ref DISPLAYCONFIG_SOURCE_DEVICE_NAME requestPacket);

        private class ResolvedTarget
        {
            public DISPLAYCONFIG_PATH_INFO Path;
            public DISPLAYCONFIG_TARGET_DEVICE_NAME TargetName;
            public string StableId;
            public string FriendlyName;
            public string ConnectionType;
            public bool IsActive;
            public bool IsAvailable;
        }

        public static List<MonitorInfo> GetMonitors(AppConfig config, bool updateSavedProfiles)
        {
            List<MonitorInfo> result = new List<MonitorInfo>();
            HashSet<string> seenIds = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            DISPLAYCONFIG_PATH_INFO[] paths;
            DISPLAYCONFIG_MODE_INFO[] modes;
            if (!QueryConfig(QDC_ALL_PATHS, out paths, out modes))
            {
                return result;
            }

            // Build lookup of active paths keyed by adapter+target
            Dictionary<string, DISPLAYCONFIG_PATH_INFO> activeByTarget = new Dictionary<string, DISPLAYCONFIG_PATH_INFO>();
            DISPLAYCONFIG_PATH_INFO[] activePaths;
            DISPLAYCONFIG_MODE_INFO[] activeModes;
            if (QueryConfig(QDC_ONLY_ACTIVE_PATHS, out activePaths, out activeModes))
            {
                for (int i = 0; i < activePaths.Length; i++)
                {
                    string tKey = MakeRuntimeTargetKey(activePaths[i].targetInfo.adapterId, activePaths[i].targetInfo.id);
                    if (!activeByTarget.ContainsKey(tKey))
                    {
                        activeByTarget[tKey] = activePaths[i];
                    }
                }
            }
            else
            {
                activePaths = new DISPLAYCONFIG_PATH_INFO[0];
                activeModes = new DISPLAYCONFIG_MODE_INFO[0];
            }

            Dictionary<string, ResolvedTarget> uniqueTargets = new Dictionary<string, ResolvedTarget>();
            for (int i = 0; i < paths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = paths[i];
                bool isAvail = p.targetInfo.targetAvailable != 0;
                string tKey = MakeRuntimeTargetKey(p.targetInfo.adapterId, p.targetInfo.id);
                bool isActive = activeByTarget.ContainsKey(tKey);

                if (!isAvail && !isActive) continue;

                if (uniqueTargets.ContainsKey(tKey))
                {
                    if (isActive && !uniqueTargets[tKey].IsActive)
                    {
                        uniqueTargets[tKey].Path = activeByTarget[tKey];
                        uniqueTargets[tKey].IsActive = true;
                        uniqueTargets[tKey].IsAvailable = isAvail;
                    }
                    continue;
                }

                DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(p.targetInfo.adapterId, p.targetInfo.id);
                ResolvedTarget rt = new ResolvedTarget();
                rt.Path = isActive ? activeByTarget[tKey] : p;
                rt.TargetName = tn;
                rt.IsActive = isActive;
                rt.IsAvailable = isAvail;
                rt.ConnectionType = FormatTechnology(rt.Path.targetInfo.outputTechnology);
                rt.FriendlyName = BuildFriendlyName(tn, rt.ConnectionType, rt.Path.targetInfo.id);
                rt.StableId = BuildStableId(tn, rt.Path.targetInfo.id, rt.FriendlyName);
                uniqueTargets[tKey] = rt;
            }

            bool configChanged = false;
            foreach (ResolvedTarget rt in uniqueTargets.Values)
            {
                MonitorInfo mi = new MonitorInfo();
                mi.StableId = rt.StableId;
                mi.HardwareName = rt.FriendlyName;
                mi.FriendlyName = (config != null) ? config.GetDisplayLabel(rt.StableId, rt.FriendlyName) : rt.FriendlyName;
                mi.ConnectionType = rt.ConnectionType;
                mi.IsConnected = rt.IsAvailable || rt.IsActive;
                mi.IsActive = rt.IsActive;
                mi.TargetId = rt.Path.targetInfo.id;
                mi.SourceId = rt.Path.sourceInfo.id;
                mi.AdapterLowPart = rt.Path.targetInfo.adapterId.LowPart;
                mi.AdapterHighPart = rt.Path.targetInfo.adapterId.HighPart;

                if (rt.IsActive)
                {
                    mi.GdiDeviceName = QuerySourceGdiName(rt.Path.sourceInfo.adapterId, rt.Path.sourceInfo.id);
                    if (rt.Path.targetInfo.refreshRate.Denominator > 0)
                    {
                        mi.RefreshHz = (double)rt.Path.targetInfo.refreshRate.Numerator /
                                       (double)rt.Path.targetInfo.refreshRate.Denominator;
                    }

                    DISPLAYCONFIG_MODE_INFO srcMode;
                    bool hasSrc = TryGetMode(activeModes, rt.Path.sourceInfo.modeInfoIdx, out srcMode);
                    if (hasSrc && srcMode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
                    {
                        int w, h, px, py;
                        ReadSourceModeGeometry(srcMode, out w, out h, out px, out py);
                        mi.Width = w;
                        mi.Height = h;
                        mi.PosX = px;
                        mi.PosY = py;
                        mi.IsPrimary = (px == 0 && py == 0);
                    }

                    if (updateSavedProfiles && config != null)
                    {
                        SavedMonitorProfile profile = CaptureProfile(rt, activeModes, mi);
                        config.UpsertProfile(profile);
                        configChanged = true;
                    }
                }
                else if (config != null)
                {
                    SavedMonitorProfile saved = config.FindProfile(rt.StableId);
                    if (saved != null)
                    {
                        mi.Width = saved.Width;
                        mi.Height = saved.Height;
                        mi.PosX = saved.PosX;
                        mi.PosY = saved.PosY;
                    }
                }

                result.Add(mi);
                seenIds.Add(mi.StableId);
            }

            // Include previously seen offline monitors from config so user can still manage them
            if (config != null && config.SavedMonitors != null)
            {
                for (int i = 0; i < config.SavedMonitors.Count; i++)
                {
                    SavedMonitorProfile sp = config.SavedMonitors[i];
                    if (string.IsNullOrEmpty(sp.StableId) || seenIds.Contains(sp.StableId)) continue;
                    MonitorInfo offline = new MonitorInfo();
                    offline.StableId = sp.StableId;
                    offline.HardwareName = string.IsNullOrEmpty(sp.FriendlyName) ? "Saved Display" : sp.FriendlyName;
                    offline.FriendlyName = !string.IsNullOrEmpty(sp.CustomLabel) ? sp.CustomLabel : offline.HardwareName;
                    offline.ConnectionType = sp.ConnectionType;
                    offline.IsConnected = false;
                    offline.IsActive = false;
                    offline.IsPrimary = false;
                    offline.Width = sp.Width;
                    offline.Height = sp.Height;
                    offline.PosX = sp.PosX;
                    offline.PosY = sp.PosY;
                    result.Add(offline);
                    seenIds.Add(sp.StableId);
                }
            }

            result.Sort(delegate(MonitorInfo a, MonitorInfo b)
            {
                int cmp = b.IsConnected.CompareTo(a.IsConnected);
                if (cmp != 0) return cmp;
                cmp = b.IsActive.CompareTo(a.IsActive);
                if (cmp != 0) return cmp;
                cmp = b.IsPrimary.CompareTo(a.IsPrimary);
                if (cmp != 0) return cmp;
                return string.Compare(a.FriendlyName, b.FriendlyName, StringComparison.OrdinalIgnoreCase);
            });

            if (configChanged && config != null)
            {
                try { config.Save(); } catch { }
            }

            return result;
        }

        public static DisplayActionResult ToggleMonitors(AppConfig config, IList<string> stableIds)
        {
            if (stableIds == null || stableIds.Count == 0)
            {
                return DisplayActionResult.Fail("No monitors selected. Check at least one monitor first.", 0);
            }

            List<MonitorInfo> current = GetMonitors(config, true);
            List<string> connectedIds = new List<string>();
            bool anyActive = false;

            HashSet<string> targetSet = new HashSet<string>(stableIds, StringComparer.OrdinalIgnoreCase);
            for (int i = 0; i < current.Count; i++)
            {
                if (targetSet.Contains(current[i].StableId) && current[i].IsConnected)
                {
                    connectedIds.Add(current[i].StableId);
                    if (current[i].IsActive) anyActive = true;
                }
            }

            if (connectedIds.Count == 0)
            {
                return DisplayActionResult.Fail("Selected monitor(s) are offline / not detected by Windows.", 0);
            }

            if (anyActive)
            {
                return SetMonitorsEnabled(config, connectedIds, false);
            }
            return SetMonitorsEnabled(config, connectedIds, true);
        }

        public static DisplayPreset CapturePresetFromCurrent(AppConfig config, string name)
        {
            List<MonitorInfo> current = GetMonitors(config, true);
            DisplayPreset preset = new DisplayPreset();
            preset.Name = string.IsNullOrEmpty(name) ? "Preset " + ((config != null ? config.Presets.Count : 0) + 1) : name.Trim();
            preset.IncludeInCycle = true;
            preset.DisableUnlisted = false;
            preset.PrimaryStableId = "";

            for (int i = 0; i < current.Count; i++)
            {
                MonitorInfo mi = current[i];
                bool enabled = mi.IsConnected && mi.IsActive;
                preset.SetMonitorState(mi.StableId, enabled);
                if (enabled && mi.IsPrimary && string.IsNullOrEmpty(preset.PrimaryStableId))
                {
                    preset.PrimaryStableId = mi.StableId;
                }
            }
            return preset;
        }

        public static string BuildPresetSummary(AppConfig config, DisplayPreset preset)
        {
            if (preset == null || preset.Monitors == null || preset.Monitors.Count == 0)
            {
                return "No displays configured";
            }

            List<string> onNames = new List<string>();
            List<string> offNames = new List<string>();
            for (int i = 0; i < preset.Monitors.Count; i++)
            {
                PresetMonitorState ms = preset.Monitors[i];
                string label = (config != null) ? config.GetDisplayLabel(ms.StableId, ms.StableId) : ms.StableId;
                if (ms.Enabled)
                {
                    if (!string.IsNullOrEmpty(preset.PrimaryStableId) &&
                        string.Equals(preset.PrimaryStableId, ms.StableId, StringComparison.OrdinalIgnoreCase))
                    {
                        label += "*";
                    }
                    onNames.Add(label);
                }
                else
                {
                    offNames.Add(label);
                }
            }

            List<string> parts = new List<string>();
            if (onNames.Count > 0) parts.Add("ON: " + string.Join(", ", onNames.ToArray()));
            if (offNames.Count > 0) parts.Add("OFF: " + string.Join(", ", offNames.ToArray()));
            if (preset.DisableUnlisted) parts.Add("Strict");
            return string.Join(" \u00B7 ", parts.ToArray());
        }

        public static DisplayActionResult CyclePreset(AppConfig config)
        {
            if (config == null)
            {
                return DisplayActionResult.Fail("Config unavailable.", 0);
            }

            List<DisplayPreset> cycle = config.GetCyclePresets();
            if (cycle.Count == 0)
            {
                return DisplayActionResult.Fail("No presets are marked 'Include in cycle'.", 0);
            }

            int nextIdx = 0;
            if (!string.IsNullOrEmpty(config.LastAppliedPresetId))
            {
                for (int i = 0; i < cycle.Count; i++)
                {
                    if (string.Equals(cycle[i].Id, config.LastAppliedPresetId, StringComparison.OrdinalIgnoreCase))
                    {
                        nextIdx = (i + 1) % cycle.Count;
                        break;
                    }
                }
            }
            else if (cycle.Count > 1)
            {
                // On first cycle, pick a preset that differs from the current active layout if possible
                List<MonitorInfo> current = GetMonitors(config, false);
                for (int i = 0; i < cycle.Count; i++)
                {
                    if (!MatchesCurrentState(current, cycle[i]))
                    {
                        nextIdx = i;
                        break;
                    }
                }
            }

            return ApplyPreset(config, cycle[nextIdx]);
        }

        private static bool MatchesCurrentState(List<MonitorInfo> current, DisplayPreset preset)
        {
            if (current == null || preset == null) return false;
            bool anyCompared = false;
            for (int i = 0; i < current.Count; i++)
            {
                MonitorInfo mi = current[i];
                if (!mi.IsConnected) continue;
                PresetMonitorState st = preset.FindMonitorState(mi.StableId);
                if (st != null)
                {
                    anyCompared = true;
                    if (mi.IsActive != st.Enabled) return false;
                    if (st.Enabled && !string.IsNullOrEmpty(preset.PrimaryStableId) &&
                        string.Equals(preset.PrimaryStableId, mi.StableId, StringComparison.OrdinalIgnoreCase) &&
                        !mi.IsPrimary)
                    {
                        return false;
                    }
                }
                else if (preset.DisableUnlisted && mi.IsActive)
                {
                    return false;
                }
            }
            return anyCompared;
        }

        public static DisplayActionResult ApplyPreset(AppConfig config, DisplayPreset preset)
        {
            if (preset == null)
            {
                return DisplayActionResult.Fail("Preset not found.", 0);
            }

            // Snapshot currently active displays before changing anything
            GetMonitors(config, true);

            DISPLAYCONFIG_PATH_INFO[] activePaths;
            DISPLAYCONFIG_MODE_INFO[] activeModes;
            if (!QueryConfig(QDC_ONLY_ACTIVE_PATHS, out activePaths, out activeModes))
            {
                return DisplayActionResult.Fail("Could not query active displays.", Marshal.GetLastWin32Error());
            }

            DISPLAYCONFIG_PATH_INFO[] allPaths;
            DISPLAYCONFIG_MODE_INFO[] allModes;
            if (!QueryConfig(QDC_ALL_PATHS, out allPaths, out allModes))
            {
                return DisplayActionResult.Fail("Could not query available displays.", Marshal.GetLastWin32Error());
            }

            // Build active target lookup
            Dictionary<string, DISPLAYCONFIG_PATH_INFO> activePathByStableId = new Dictionary<string, DISPLAYCONFIG_PATH_INFO>(StringComparer.OrdinalIgnoreCase);
            Dictionary<string, string> runtimeTargetToStable = new Dictionary<string, string>();
            for (int i = 0; i < activePaths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = activePaths[i];
                DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(p.targetInfo.adapterId, p.targetInfo.id);
                string tech = FormatTechnology(p.targetInfo.outputTechnology);
                string friendly = BuildFriendlyName(tn, tech, p.targetInfo.id);
                string stableId = BuildStableId(tn, p.targetInfo.id, friendly);
                if (!activePathByStableId.ContainsKey(stableId))
                {
                    activePathByStableId[stableId] = p;
                }
                runtimeTargetToStable[MakeRuntimeTargetKey(p.targetInfo.adapterId, p.targetInfo.id)] = stableId;
            }

            // Collect all available candidate paths (active or inactive) by stableId
            Dictionary<string, List<DISPLAYCONFIG_PATH_INFO>> availableByStableId = new Dictionary<string, List<DISPLAYCONFIG_PATH_INFO>>(StringComparer.OrdinalIgnoreCase);
            Dictionary<string, string> friendlyByStableId = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            for (int i = 0; i < allPaths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = allPaths[i];
                string tKey = MakeRuntimeTargetKey(p.targetInfo.adapterId, p.targetInfo.id);
                bool isAvail = p.targetInfo.targetAvailable != 0;
                if (!isAvail && !runtimeTargetToStable.ContainsKey(tKey)) continue;

                DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(p.targetInfo.adapterId, p.targetInfo.id);
                string tech = FormatTechnology(p.targetInfo.outputTechnology);
                string friendly = BuildFriendlyName(tn, tech, p.targetInfo.id);
                string stableId = BuildStableId(tn, p.targetInfo.id, friendly);

                if (!availableByStableId.ContainsKey(stableId))
                {
                    availableByStableId[stableId] = new List<DISPLAYCONFIG_PATH_INFO>();
                    friendlyByStableId[stableId] = (config != null) ? config.GetDisplayLabel(stableId, friendly) : friendly;
                }
                availableByStableId[stableId].Add(p);
            }

            // Determine desired connected active set atomically
            List<string> keptActiveIds = new List<string>();
            List<string> newlyEnableIds = new List<string>();
            List<string> missingDesiredLabels = new List<string>();

            foreach (KeyValuePair<string, List<DISPLAYCONFIG_PATH_INFO>> kv in availableByStableId)
            {
                string stableId = kv.Key;
                bool isCurrentlyActive = activePathByStableId.ContainsKey(stableId);
                PresetMonitorState st = preset.FindMonitorState(stableId);

                bool wantOn;
                if (st != null)
                {
                    wantOn = st.Enabled;
                }
                else
                {
                    wantOn = preset.DisableUnlisted ? false : isCurrentlyActive;
                }

                if (wantOn)
                {
                    if (isCurrentlyActive) keptActiveIds.Add(stableId);
                    else newlyEnableIds.Add(stableId);
                }
            }

            if (preset.Monitors != null)
            {
                for (int i = 0; i < preset.Monitors.Count; i++)
                {
                    PresetMonitorState st = preset.Monitors[i];
                    if (st.Enabled && !availableByStableId.ContainsKey(st.StableId))
                    {
                        missingDesiredLabels.Add(config != null ? config.GetDisplayLabel(st.StableId, st.StableId) : st.StableId);
                    }
                }
            }

            if (keptActiveIds.Count == 0 && newlyEnableIds.Count == 0)
            {
                if (missingDesiredLabels.Count > 0)
                {
                    return DisplayActionResult.Fail(
                        "Cannot apply '" + preset.Name + "': " + string.Join(", ", missingDesiredLabels.ToArray()) + " offline. Keeping current display(s) ON.",
                        0);
                }
                return DisplayActionResult.Fail(
                    "Refused '" + preset.Name + "': preset would leave zero displays active.",
                    0);
            }

            // Start with kept active paths compacted cleanly
            List<DISPLAYCONFIG_PATH_INFO> keptPathList = new List<DISPLAYCONFIG_PATH_INFO>();
            Dictionary<string, uint> keptSourceModeIdxByStableId = new Dictionary<string, uint>(StringComparer.OrdinalIgnoreCase);
            for (int i = 0; i < keptActiveIds.Count; i++)
            {
                keptPathList.Add(activePathByStableId[keptActiveIds[i]]);
            }

            DISPLAYCONFIG_PATH_INFO[] keptPathsArr;
            DISPLAYCONFIG_MODE_INFO[] keptModesArr;
            CompactPathsAndModes(keptPathList, activeModes, out keptPathsArr, out keptModesArr);

            Dictionary<string, HashSet<uint>> usedSourcesByAdapter = new Dictionary<string, HashSet<uint>>();
            for (int i = 0; i < keptActiveIds.Count; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = keptPathsArr[i];
                string aKey = MakeAdapterKey(p.sourceInfo.adapterId);
                if (!usedSourcesByAdapter.ContainsKey(aKey))
                {
                    usedSourcesByAdapter[aKey] = new HashSet<uint>();
                }
                usedSourcesByAdapter[aKey].Add(p.sourceInfo.id);
                if (p.sourceInfo.modeInfoIdx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID)
                {
                    keptSourceModeIdxByStableId[keptActiveIds[i]] = p.sourceInfo.modeInfoIdx;
                }
            }

            List<DISPLAYCONFIG_PATH_INFO> pathsWithSaved = new List<DISPLAYCONFIG_PATH_INFO>(keptPathsArr);
            List<DISPLAYCONFIG_MODE_INFO> modesWithSaved = new List<DISPLAYCONFIG_MODE_INFO>(keptModesArr);
            Dictionary<string, uint> savedSrcModeIdxByStableId = new Dictionary<string, uint>(keptSourceModeIdxByStableId, StringComparer.OrdinalIgnoreCase);

            List<DISPLAYCONFIG_PATH_INFO> pathsAutoMode = new List<DISPLAYCONFIG_PATH_INFO>(keptPathsArr);
            List<DISPLAYCONFIG_MODE_INFO> modesAutoMode = new List<DISPLAYCONFIG_MODE_INFO>(keptModesArr);

            bool allHaveSavedModes = true;
            for (int n = 0; n < newlyEnableIds.Count; n++)
            {
                string stableId = newlyEnableIds[n];
                List<DISPLAYCONFIG_PATH_INFO> candidates = availableByStableId[stableId];
                SavedMonitorProfile profile = (config != null) ? config.FindProfile(stableId) : null;

                string aKey = MakeAdapterKey(candidates[0].sourceInfo.adapterId);
                if (!usedSourcesByAdapter.ContainsKey(aKey))
                {
                    usedSourcesByAdapter[aKey] = new HashSet<uint>();
                }
                HashSet<uint> usedSources = usedSourcesByAdapter[aKey];

                DISPLAYCONFIG_PATH_INFO chosen = candidates[0];
                bool foundFree = false;
                if (profile != null)
                {
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        if (candidates[i].sourceInfo.id == profile.SourceId && !usedSources.Contains(candidates[i].sourceInfo.id))
                        {
                            chosen = candidates[i];
                            foundFree = true;
                            break;
                        }
                    }
                }
                if (!foundFree)
                {
                    uint bestSource = uint.MaxValue;
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        uint sid = candidates[i].sourceInfo.id;
                        if (!usedSources.Contains(sid) && sid < bestSource)
                        {
                            bestSource = sid;
                            chosen = candidates[i];
                            foundFree = true;
                        }
                    }
                }

                if (!foundFree)
                {
                    return DisplayActionResult.Fail("No free display source available for " + friendlyByStableId[stableId] + ".", 0);
                }

                usedSources.Add(chosen.sourceInfo.id);

                DISPLAYCONFIG_PATH_INFO autoPath = chosen;
                autoPath.flags = DISPLAYCONFIG_PATH_ACTIVE;
                autoPath.sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                autoPath.targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                pathsAutoMode.Add(autoPath);

                DISPLAYCONFIG_PATH_INFO savedPath = autoPath;
                if (profile != null &&
                    !string.IsNullOrEmpty(profile.RawSourceModeBase64) &&
                    !string.IsNullOrEmpty(profile.RawTargetModeBase64))
                {
                    try
                    {
                        DISPLAYCONFIG_MODE_INFO srcMode = BytesToMode(Convert.FromBase64String(profile.RawSourceModeBase64));
                        DISPLAYCONFIG_MODE_INFO tgtMode = BytesToMode(Convert.FromBase64String(profile.RawTargetModeBase64));

                        srcMode.adapterId = chosen.sourceInfo.adapterId;
                        srcMode.id = chosen.sourceInfo.id;
                        tgtMode.adapterId = chosen.targetInfo.adapterId;
                        tgtMode.id = chosen.targetInfo.id;

                        int sw, sh, spx, spy;
                        ReadSourceModeGeometry(srcMode, out sw, out sh, out spx, out spy);
                        if (OverlapsExistingSource(modesWithSaved, spx, spy, sw, sh))
                        {
                            int nextX = GetRightmostEdge(modesWithSaved);
                            WriteSourceModePosition(ref srcMode, nextX, 0);
                        }

                        if (profile.Rotation != 0) savedPath.targetInfo.rotation = profile.Rotation;
                        if (profile.Scaling != 0) savedPath.targetInfo.scaling = profile.Scaling;
                        if (profile.RefreshDen != 0)
                        {
                            savedPath.targetInfo.refreshRate.Numerator = profile.RefreshNum;
                            savedPath.targetInfo.refreshRate.Denominator = profile.RefreshDen;
                        }
                        if (profile.ScanLineOrdering != 0)
                        {
                            savedPath.targetInfo.scanLineOrdering = profile.ScanLineOrdering;
                        }

                        uint srcIdx = (uint)modesWithSaved.Count;
                        modesWithSaved.Add(srcMode);
                        uint tgtIdx = (uint)modesWithSaved.Count;
                        modesWithSaved.Add(tgtMode);

                        savedPath.sourceInfo.modeInfoIdx = srcIdx;
                        savedPath.targetInfo.modeInfoIdx = tgtIdx;
                        savedSrcModeIdxByStableId[stableId] = srcIdx;
                    }
                    catch
                    {
                        allHaveSavedModes = false;
                    }
                }
                else
                {
                    allHaveSavedModes = false;
                }

                pathsWithSaved.Add(savedPath);
            }

            // Apply primary shift on saved-mode array and kept array
            DISPLAYCONFIG_PATH_INFO[] savedPathsArr = pathsWithSaved.ToArray();
            DISPLAYCONFIG_MODE_INFO[] savedModesArr = modesWithSaved.ToArray();
            if (!string.IsNullOrEmpty(preset.PrimaryStableId) &&
                savedSrcModeIdxByStableId.ContainsKey(preset.PrimaryStableId))
            {
                ShiftOriginToSourceMode(savedModesArr, (int)savedSrcModeIdxByStableId[preset.PrimaryStableId]);
            }
            else
            {
                EnsureOriginSourceExists(savedPathsArr, savedModesArr);
            }

            int err = -1;

            // Tier 1: Exact preserved/saved modes (atomic switch)
            if (allHaveSavedModes && savedPathsArr.Length > 0)
            {
                int vErr = SetDisplayConfig(
                    (uint)savedPathsArr.Length,
                    savedPathsArr,
                    (uint)savedModesArr.Length,
                    savedModesArr,
                    SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES);

                if (vErr == 0)
                {
                    err = SetDisplayConfig(
                        (uint)savedPathsArr.Length,
                        savedPathsArr,
                        (uint)savedModesArr.Length,
                        savedModesArr,
                        SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE);
                }
            }

            // Tier 2: Keep active modes + let Windows resolve modes for newly enabled display(s)
            if (err != 0)
            {
                DISPLAYCONFIG_PATH_INFO[] pArr = pathsAutoMode.ToArray();
                DISPLAYCONFIG_MODE_INFO[] mArr = modesAutoMode.ToArray();
                if (!string.IsNullOrEmpty(preset.PrimaryStableId) &&
                    keptSourceModeIdxByStableId.ContainsKey(preset.PrimaryStableId))
                {
                    ShiftOriginToSourceMode(mArr, (int)keptSourceModeIdxByStableId[preset.PrimaryStableId]);
                }
                else
                {
                    EnsureOriginSourceExists(pArr, mArr);
                }

                err = SetDisplayConfig(
                    (uint)pArr.Length,
                    pArr,
                    (uint)mArr.Length,
                    mArr,
                    SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE);
            }

            // Tier 3: Topology-only fallback using Windows CCD database
            if (err != 0)
            {
                DISPLAYCONFIG_PATH_INFO[] topoPaths = pathsAutoMode.ToArray();
                for (int i = 0; i < topoPaths.Length; i++)
                {
                    topoPaths[i].sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                    topoPaths[i].targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                }
                err = SetDisplayConfig(
                    (uint)topoPaths.Length,
                    topoPaths,
                    0,
                    null,
                    SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES);
            }

            if (err != 0)
            {
                return DisplayActionResult.Fail("Could not apply '" + preset.Name + "' (Windows error " + err + ").", err);
            }

            if (config != null)
            {
                config.LastAppliedPresetId = preset.Id;
                try { config.Save(); } catch { }
            }

            string msg = "Applied preset: " + preset.Name;
            if (missingDesiredLabels.Count > 0)
            {
                msg += " (offline: " + string.Join(", ", missingDesiredLabels.ToArray()) + ")";
            }
            return DisplayActionResult.Ok(msg, newlyEnableIds.Count > 0, keptActiveIds.Count < activePaths.Length);
        }

        private static void ShiftOriginToSourceMode(DISPLAYCONFIG_MODE_INFO[] modes, int primaryModeIdx)
        {
            if (modes == null || primaryModeIdx < 0 || primaryModeIdx >= modes.Length) return;
            if (modes[primaryModeIdx].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) return;

            int pw, ph, px, py;
            ReadSourceModeGeometry(modes[primaryModeIdx], out pw, out ph, out px, out py);
            if (px == 0 && py == 0) return;

            for (int i = 0; i < modes.Length; i++)
            {
                if (modes[i].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) continue;
                int w, h, x, y;
                ReadSourceModeGeometry(modes[i], out w, out h, out x, out y);
                WriteSourceModePosition(ref modes[i], x - px, y - py);
            }
        }

        public static DisplayActionResult SetMonitorsEnabled(AppConfig config, IList<string> stableIds, bool enable)
        {
            if (stableIds == null || stableIds.Count == 0)
            {
                return DisplayActionResult.Fail("No monitors selected.", 0);
            }

            if (enable)
            {
                return EnableMonitors(config, stableIds);
            }
            return DisableMonitors(config, stableIds);
        }

        private static DisplayActionResult DisableMonitors(AppConfig config, IList<string> stableIds)
        {
            HashSet<string> disableSet = new HashSet<string>(stableIds, StringComparer.OrdinalIgnoreCase);
            DISPLAYCONFIG_PATH_INFO[] activePaths;
            DISPLAYCONFIG_MODE_INFO[] activeModes;
            if (!QueryConfig(QDC_ONLY_ACTIVE_PATHS, out activePaths, out activeModes))
            {
                return DisplayActionResult.Fail("Could not query active displays.", Marshal.GetLastWin32Error());
            }

            List<DISPLAYCONFIG_PATH_INFO> keptPaths = new List<DISPLAYCONFIG_PATH_INFO>();
            List<string> disabledNames = new List<string>();
            bool profileUpdated = false;

            for (int i = 0; i < activePaths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = activePaths[i];
                DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(p.targetInfo.adapterId, p.targetInfo.id);
                string tech = FormatTechnology(p.targetInfo.outputTechnology);
                string friendly = BuildFriendlyName(tn, tech, p.targetInfo.id);
                string stableId = BuildStableId(tn, p.targetInfo.id, friendly);

                if (disableSet.Contains(stableId))
                {
                    if (config != null)
                    {
                        ResolvedTarget rt = new ResolvedTarget();
                        rt.Path = p;
                        rt.TargetName = tn;
                        rt.StableId = stableId;
                        rt.FriendlyName = friendly;
                        rt.ConnectionType = tech;
                        rt.IsActive = true;
                        rt.IsAvailable = true;

                        MonitorInfo mi = new MonitorInfo();
                        mi.StableId = stableId;
                        mi.FriendlyName = friendly;
                        mi.ConnectionType = tech;
                        DISPLAYCONFIG_MODE_INFO srcMode;
                        if (TryGetMode(activeModes, p.sourceInfo.modeInfoIdx, out srcMode) &&
                            srcMode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE)
                        {
                            int w, h, px, py;
                            ReadSourceModeGeometry(srcMode, out w, out h, out px, out py);
                            mi.Width = w;
                            mi.Height = h;
                            mi.PosX = px;
                            mi.PosY = py;
                            mi.IsPrimary = (px == 0 && py == 0);
                        }
                        config.UpsertProfile(CaptureProfile(rt, activeModes, mi));
                        profileUpdated = true;
                    }
                    if (!disabledNames.Contains(friendly)) disabledNames.Add(friendly);
                }
                else
                {
                    keptPaths.Add(p);
                }
            }

            if (profileUpdated && config != null)
            {
                try { config.Save(); } catch { }
            }

            if (disabledNames.Count == 0)
            {
                return DisplayActionResult.Ok("Selected monitor(s) are already OFF.", false, false);
            }

            if (keptPaths.Count == 0)
            {
                return DisplayActionResult.Fail("Refused: cannot turn off the last active monitor.", 0);
            }

            DISPLAYCONFIG_PATH_INFO[] compactPaths;
            DISPLAYCONFIG_MODE_INFO[] compactModes;
            CompactPathsAndModes(keptPaths, activeModes, out compactPaths, out compactModes);
            EnsureOriginSourceExists(compactPaths, compactModes);

            int err = SetDisplayConfig(
                (uint)compactPaths.Length,
                compactPaths,
                (uint)compactModes.Length,
                compactModes,
                SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE);

            if (err != 0)
            {
                // Fallback: clear mode indices and let Windows pick modes from its database
                DISPLAYCONFIG_PATH_INFO[] topoPaths = (DISPLAYCONFIG_PATH_INFO[])compactPaths.Clone();
                for (int i = 0; i < topoPaths.Length; i++)
                {
                    topoPaths[i].sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                    topoPaths[i].targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                }
                err = SetDisplayConfig(
                    (uint)topoPaths.Length,
                    topoPaths,
                    0,
                    null,
                    SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES);
            }

            if (err != 0)
            {
                return DisplayActionResult.Fail("Windows rejected display change (error " + err + ").", err);
            }

            return DisplayActionResult.Ok("Turned OFF: " + string.Join(", ", disabledNames.ToArray()), false, true);
        }

        private static DisplayActionResult EnableMonitors(AppConfig config, IList<string> stableIds)
        {
            HashSet<string> enableSet = new HashSet<string>(stableIds, StringComparer.OrdinalIgnoreCase);

            DISPLAYCONFIG_PATH_INFO[] activePaths;
            DISPLAYCONFIG_MODE_INFO[] activeModes;
            if (!QueryConfig(QDC_ONLY_ACTIVE_PATHS, out activePaths, out activeModes))
            {
                return DisplayActionResult.Fail("Could not query active displays.", Marshal.GetLastWin32Error());
            }

            DISPLAYCONFIG_PATH_INFO[] allPaths;
            DISPLAYCONFIG_MODE_INFO[] allModes;
            if (!QueryConfig(QDC_ALL_PATHS, out allPaths, out allModes))
            {
                return DisplayActionResult.Fail("Could not query available displays.", Marshal.GetLastWin32Error());
            }

            // Track currently active targets and used source IDs per adapter
            HashSet<string> activeTargetKeys = new HashSet<string>();
            Dictionary<string, HashSet<uint>> usedSourcesByAdapter = new Dictionary<string, HashSet<uint>>();
            List<DISPLAYCONFIG_PATH_INFO> basePaths = new List<DISPLAYCONFIG_PATH_INFO>();

            for (int i = 0; i < activePaths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = activePaths[i];
                basePaths.Add(p);
                activeTargetKeys.Add(MakeRuntimeTargetKey(p.targetInfo.adapterId, p.targetInfo.id));
                string aKey = MakeAdapterKey(p.sourceInfo.adapterId);
                if (!usedSourcesByAdapter.ContainsKey(aKey))
                {
                    usedSourcesByAdapter[aKey] = new HashSet<uint>();
                }
                usedSourcesByAdapter[aKey].Add(p.sourceInfo.id);
            }

            // Collect candidate paths for each requested offline-but-available target
            Dictionary<string, List<DISPLAYCONFIG_PATH_INFO>> candidatesByStableId = new Dictionary<string, List<DISPLAYCONFIG_PATH_INFO>>(StringComparer.OrdinalIgnoreCase);
            Dictionary<string, string> friendlyByStableId = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

            for (int i = 0; i < allPaths.Length; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = allPaths[i];
                if (p.targetInfo.targetAvailable == 0) continue;

                string tKey = MakeRuntimeTargetKey(p.targetInfo.adapterId, p.targetInfo.id);
                if (activeTargetKeys.Contains(tKey)) continue;

                DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(p.targetInfo.adapterId, p.targetInfo.id);
                string tech = FormatTechnology(p.targetInfo.outputTechnology);
                string friendly = BuildFriendlyName(tn, tech, p.targetInfo.id);
                string stableId = BuildStableId(tn, p.targetInfo.id, friendly);

                if (!enableSet.Contains(stableId)) continue;

                if (!candidatesByStableId.ContainsKey(stableId))
                {
                    candidatesByStableId[stableId] = new List<DISPLAYCONFIG_PATH_INFO>();
                    friendlyByStableId[stableId] = friendly;
                }
                candidatesByStableId[stableId].Add(p);
            }

            if (candidatesByStableId.Count == 0)
            {
                // Distinguish already-ON from offline
                bool alreadyActive = false;
                for (int i = 0; i < activePaths.Length; i++)
                {
                    DISPLAYCONFIG_TARGET_DEVICE_NAME tn = QueryTargetName(activePaths[i].targetInfo.adapterId, activePaths[i].targetInfo.id);
                    string tech = FormatTechnology(activePaths[i].targetInfo.outputTechnology);
                    string friendly = BuildFriendlyName(tn, tech, activePaths[i].targetInfo.id);
                    string stableId = BuildStableId(tn, activePaths[i].targetInfo.id, friendly);
                    if (enableSet.Contains(stableId))
                    {
                        alreadyActive = true;
                        break;
                    }
                }
                if (alreadyActive)
                {
                    return DisplayActionResult.Ok("Selected monitor(s) are already ON.", false, false);
                }
                return DisplayActionResult.Fail("Selected monitor(s) are offline / not detected by Windows.", 0);
            }

            // Build candidate path sets: Attempt 1 uses saved mode structs, Attempt 2 uses INVALID mode indices on new paths
            List<DISPLAYCONFIG_PATH_INFO> pathsWithSaved = new List<DISPLAYCONFIG_PATH_INFO>(basePaths);
            List<DISPLAYCONFIG_MODE_INFO> modesWithSaved = new List<DISPLAYCONFIG_MODE_INFO>(activeModes);

            List<DISPLAYCONFIG_PATH_INFO> pathsAutoMode = new List<DISPLAYCONFIG_PATH_INFO>(basePaths);
            List<DISPLAYCONFIG_MODE_INFO> modesAutoMode = new List<DISPLAYCONFIG_MODE_INFO>(activeModes);

            List<string> enabledNames = new List<string>();
            bool allHaveSavedModes = true;

            foreach (KeyValuePair<string, List<DISPLAYCONFIG_PATH_INFO>> kv in candidatesByStableId)
            {
                string stableId = kv.Key;
                List<DISPLAYCONFIG_PATH_INFO> candidates = kv.Value;
                SavedMonitorProfile profile = (config != null) ? config.FindProfile(stableId) : null;

                string aKey = MakeAdapterKey(candidates[0].sourceInfo.adapterId);
                if (!usedSourcesByAdapter.ContainsKey(aKey))
                {
                    usedSourcesByAdapter[aKey] = new HashSet<uint>();
                }
                HashSet<uint> usedSources = usedSourcesByAdapter[aKey];

                // Pick preferred unused sourceId (saved SourceId first, else lowest free)
                DISPLAYCONFIG_PATH_INFO chosen = candidates[0];
                bool foundFree = false;
                if (profile != null)
                {
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        if (candidates[i].sourceInfo.id == profile.SourceId && !usedSources.Contains(candidates[i].sourceInfo.id))
                        {
                            chosen = candidates[i];
                            foundFree = true;
                            break;
                        }
                    }
                }
                if (!foundFree)
                {
                    uint bestSource = uint.MaxValue;
                    for (int i = 0; i < candidates.Count; i++)
                    {
                        uint sid = candidates[i].sourceInfo.id;
                        if (!usedSources.Contains(sid) && sid < bestSource)
                        {
                            bestSource = sid;
                            chosen = candidates[i];
                            foundFree = true;
                        }
                    }
                }

                if (!foundFree)
                {
                    return DisplayActionResult.Fail("No free display source available to extend " + friendlyByStableId[stableId] + ".", 0);
                }

                usedSources.Add(chosen.sourceInfo.id);
                enabledNames.Add(friendlyByStableId[stableId]);

                // Auto-mode path
                DISPLAYCONFIG_PATH_INFO autoPath = chosen;
                autoPath.flags = DISPLAYCONFIG_PATH_ACTIVE;
                autoPath.sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                autoPath.targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                pathsAutoMode.Add(autoPath);

                // Saved-mode path
                DISPLAYCONFIG_PATH_INFO savedPath = autoPath;
                if (profile != null &&
                    !string.IsNullOrEmpty(profile.RawSourceModeBase64) &&
                    !string.IsNullOrEmpty(profile.RawTargetModeBase64))
                {
                    try
                    {
                        DISPLAYCONFIG_MODE_INFO srcMode = BytesToMode(Convert.FromBase64String(profile.RawSourceModeBase64));
                        DISPLAYCONFIG_MODE_INFO tgtMode = BytesToMode(Convert.FromBase64String(profile.RawTargetModeBase64));

                        srcMode.adapterId = chosen.sourceInfo.adapterId;
                        srcMode.id = chosen.sourceInfo.id;
                        tgtMode.adapterId = chosen.targetInfo.adapterId;
                        tgtMode.id = chosen.targetInfo.id;

                        // Avoid overlapping an already-active monitor's origin/bounds
                        int sw, sh, spx, spy;
                        ReadSourceModeGeometry(srcMode, out sw, out sh, out spx, out spy);
                        if (OverlapsExistingSource(modesWithSaved, spx, spy, sw, sh))
                        {
                            int nextX = GetRightmostEdge(modesWithSaved);
                            WriteSourceModePosition(ref srcMode, nextX, 0);
                        }

                        if (profile.Rotation != 0) savedPath.targetInfo.rotation = profile.Rotation;
                        if (profile.Scaling != 0) savedPath.targetInfo.scaling = profile.Scaling;
                        if (profile.RefreshDen != 0)
                        {
                            savedPath.targetInfo.refreshRate.Numerator = profile.RefreshNum;
                            savedPath.targetInfo.refreshRate.Denominator = profile.RefreshDen;
                        }
                        if (profile.ScanLineOrdering != 0)
                        {
                            savedPath.targetInfo.scanLineOrdering = profile.ScanLineOrdering;
                        }

                        uint srcIdx = (uint)modesWithSaved.Count;
                        modesWithSaved.Add(srcMode);
                        uint tgtIdx = (uint)modesWithSaved.Count;
                        modesWithSaved.Add(tgtMode);

                        savedPath.sourceInfo.modeInfoIdx = srcIdx;
                        savedPath.targetInfo.modeInfoIdx = tgtIdx;
                    }
                    catch
                    {
                        allHaveSavedModes = false;
                    }
                }
                else
                {
                    allHaveSavedModes = false;
                }

                pathsWithSaved.Add(savedPath);
            }

            int err = -1;

            // Attempt 1: Restore exact saved resolution/position/refresh rate if available & valid
            if (allHaveSavedModes)
            {
                DISPLAYCONFIG_PATH_INFO[] pArr = pathsWithSaved.ToArray();
                DISPLAYCONFIG_MODE_INFO[] mArr = modesWithSaved.ToArray();
                EnsureOriginSourceExists(pArr, mArr);

                int vErr = SetDisplayConfig(
                    (uint)pArr.Length,
                    pArr,
                    (uint)mArr.Length,
                    mArr,
                    SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES);

                if (vErr == 0)
                {
                    err = SetDisplayConfig(
                        (uint)pArr.Length,
                        pArr,
                        (uint)mArr.Length,
                        mArr,
                        SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE);
                }
            }

            // Attempt 2: Keep active monitors intact, let Windows pick best mode/position for new monitor(s)
            if (err != 0)
            {
                DISPLAYCONFIG_PATH_INFO[] pArr = pathsAutoMode.ToArray();
                DISPLAYCONFIG_MODE_INFO[] mArr = modesAutoMode.ToArray();
                err = SetDisplayConfig(
                    (uint)pArr.Length,
                    pArr,
                    (uint)mArr.Length,
                    mArr,
                    SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE);
            }

            // Attempt 3: Topology-only call using Windows CCD database
            if (err != 0)
            {
                DISPLAYCONFIG_PATH_INFO[] topoPaths = pathsAutoMode.ToArray();
                for (int i = 0; i < topoPaths.Length; i++)
                {
                    topoPaths[i].sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                    topoPaths[i].targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                }
                err = SetDisplayConfig(
                    (uint)topoPaths.Length,
                    topoPaths,
                    0,
                    null,
                    SDC_APPLY | SDC_TOPOLOGY_SUPPLIED | SDC_ALLOW_PATH_ORDER_CHANGES);
            }

            if (err != 0)
            {
                return DisplayActionResult.Fail("Windows rejected display change (error " + err + ").", err);
            }

            return DisplayActionResult.Ok("Turned ON: " + string.Join(", ", enabledNames.ToArray()), true, false);
        }

        private static void CompactPathsAndModes(
            List<DISPLAYCONFIG_PATH_INFO> keptPaths,
            DISPLAYCONFIG_MODE_INFO[] originalModes,
            out DISPLAYCONFIG_PATH_INFO[] outPaths,
            out DISPLAYCONFIG_MODE_INFO[] outModes)
        {
            List<DISPLAYCONFIG_MODE_INFO> newModes = new List<DISPLAYCONFIG_MODE_INFO>();
            Dictionary<uint, uint> indexMap = new Dictionary<uint, uint>();

            outPaths = new DISPLAYCONFIG_PATH_INFO[keptPaths.Count];
            for (int i = 0; i < keptPaths.Count; i++)
            {
                DISPLAYCONFIG_PATH_INFO p = keptPaths[i];
                p.flags = DISPLAYCONFIG_PATH_ACTIVE;

                if (p.sourceInfo.modeInfoIdx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID &&
                    originalModes != null &&
                    p.sourceInfo.modeInfoIdx < (uint)originalModes.Length)
                {
                    uint newIdx;
                    if (!indexMap.TryGetValue(p.sourceInfo.modeInfoIdx, out newIdx))
                    {
                        newIdx = (uint)newModes.Count;
                        newModes.Add(CloneMode(originalModes[p.sourceInfo.modeInfoIdx]));
                        indexMap[p.sourceInfo.modeInfoIdx] = newIdx;
                    }
                    p.sourceInfo.modeInfoIdx = newIdx;
                }
                else
                {
                    p.sourceInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                }

                if (p.targetInfo.modeInfoIdx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID &&
                    originalModes != null &&
                    p.targetInfo.modeInfoIdx < (uint)originalModes.Length)
                {
                    uint newIdx;
                    if (!indexMap.TryGetValue(p.targetInfo.modeInfoIdx, out newIdx))
                    {
                        newIdx = (uint)newModes.Count;
                        newModes.Add(CloneMode(originalModes[p.targetInfo.modeInfoIdx]));
                        indexMap[p.targetInfo.modeInfoIdx] = newIdx;
                    }
                    p.targetInfo.modeInfoIdx = newIdx;
                }
                else
                {
                    p.targetInfo.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
                }

                outPaths[i] = p;
            }

            outModes = newModes.ToArray();
        }

        private static void EnsureOriginSourceExists(DISPLAYCONFIG_PATH_INFO[] paths, DISPLAYCONFIG_MODE_INFO[] modes)
        {
            if (paths == null || modes == null || paths.Length == 0 || modes.Length == 0) return;

            bool hasOrigin = false;
            int firstSourceModeIdx = -1;
            int bestShiftX = 0;
            int bestShiftY = 0;

            for (int i = 0; i < modes.Length; i++)
            {
                if (modes[i].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) continue;
                int w, h, px, py;
                ReadSourceModeGeometry(modes[i], out w, out h, out px, out py);
                if (px == 0 && py == 0)
                {
                    hasOrigin = true;
                    break;
                }
                if (firstSourceModeIdx == -1)
                {
                    firstSourceModeIdx = i;
                    bestShiftX = px;
                    bestShiftY = py;
                }
            }

            if (hasOrigin || firstSourceModeIdx == -1) return;

            // Shift all active source mode positions so one lands at (0, 0)
            for (int i = 0; i < modes.Length; i++)
            {
                if (modes[i].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) continue;
                int w, h, px, py;
                ReadSourceModeGeometry(modes[i], out w, out h, out px, out py);
                WriteSourceModePosition(ref modes[i], px - bestShiftX, py - bestShiftY);
            }
        }

        private static SavedMonitorProfile CaptureProfile(ResolvedTarget rt, DISPLAYCONFIG_MODE_INFO[] modes, MonitorInfo mi)
        {
            SavedMonitorProfile sp = new SavedMonitorProfile();
            sp.StableId = rt.StableId;
            sp.FriendlyName = rt.FriendlyName;
            sp.ConnectionType = rt.ConnectionType;
            sp.SourceId = rt.Path.sourceInfo.id;
            sp.Width = mi.Width;
            sp.Height = mi.Height;
            sp.PosX = mi.PosX;
            sp.PosY = mi.PosY;
            sp.WasPrimary = mi.IsPrimary;
            sp.Rotation = rt.Path.targetInfo.rotation;
            sp.Scaling = rt.Path.targetInfo.scaling;
            sp.RefreshNum = rt.Path.targetInfo.refreshRate.Numerator;
            sp.RefreshDen = rt.Path.targetInfo.refreshRate.Denominator;
            sp.ScanLineOrdering = rt.Path.targetInfo.scanLineOrdering;
            sp.LastSeenUtc = DateTime.UtcNow;

            DISPLAYCONFIG_MODE_INFO srcMode;
            if (TryGetMode(modes, rt.Path.sourceInfo.modeInfoIdx, out srcMode))
            {
                sp.RawSourceModeBase64 = Convert.ToBase64String(ModeToBytes(srcMode));
            }

            DISPLAYCONFIG_MODE_INFO tgtMode;
            if (TryGetMode(modes, rt.Path.targetInfo.modeInfoIdx, out tgtMode))
            {
                sp.RawTargetModeBase64 = Convert.ToBase64String(ModeToBytes(tgtMode));
            }

            return sp;
        }

        private static bool QueryConfig(uint flags, out DISPLAYCONFIG_PATH_INFO[] paths, out DISPLAYCONFIG_MODE_INFO[] modes)
        {
            paths = new DISPLAYCONFIG_PATH_INFO[0];
            modes = new DISPLAYCONFIG_MODE_INFO[0];

            for (int attempt = 0; attempt < 3; attempt++)
            {
                uint pathCount, modeCount;
                int err = GetDisplayConfigBufferSizes(flags, out pathCount, out modeCount);
                if (err != 0) return false;
                if (pathCount == 0) return true;

                DISPLAYCONFIG_PATH_INFO[] pArr = new DISPLAYCONFIG_PATH_INFO[pathCount];
                DISPLAYCONFIG_MODE_INFO[] mArr = new DISPLAYCONFIG_MODE_INFO[Math.Max(1u, modeCount)];

                err = QueryDisplayConfig(flags, ref pathCount, pArr, ref modeCount, mArr, IntPtr.Zero);
                if (err == 0)
                {
                    paths = new DISPLAYCONFIG_PATH_INFO[pathCount];
                    Array.Copy(pArr, paths, (int)pathCount);
                    modes = new DISPLAYCONFIG_MODE_INFO[modeCount];
                    Array.Copy(mArr, modes, (int)modeCount);
                    return true;
                }
                if (err != 122) // ERROR_INSUFFICIENT_BUFFER
                {
                    return false;
                }
            }
            return false;
        }

        private static DISPLAYCONFIG_TARGET_DEVICE_NAME QueryTargetName(LUID adapterId, uint targetId)
        {
            DISPLAYCONFIG_TARGET_DEVICE_NAME tn = new DISPLAYCONFIG_TARGET_DEVICE_NAME();
            tn.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tn.header.size = (uint)Marshal.SizeOf(typeof(DISPLAYCONFIG_TARGET_DEVICE_NAME));
            tn.header.adapterId = adapterId;
            tn.header.id = targetId;
            DisplayConfigGetDeviceInfo(ref tn);
            return tn;
        }

        private static string QuerySourceGdiName(LUID adapterId, uint sourceId)
        {
            DISPLAYCONFIG_SOURCE_DEVICE_NAME sn = new DISPLAYCONFIG_SOURCE_DEVICE_NAME();
            sn.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            sn.header.size = (uint)Marshal.SizeOf(typeof(DISPLAYCONFIG_SOURCE_DEVICE_NAME));
            sn.header.adapterId = adapterId;
            sn.header.id = sourceId;
            if (DisplayConfigGetDeviceInfo(ref sn) == 0)
            {
                return sn.viewGdiDeviceName ?? "";
            }
            return "";
        }

        private static bool TryGetMode(DISPLAYCONFIG_MODE_INFO[] modes, uint idx, out DISPLAYCONFIG_MODE_INFO mode)
        {
            if (modes != null && idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID && idx < (uint)modes.Length)
            {
                mode = modes[idx];
                return true;
            }
            mode = new DISPLAYCONFIG_MODE_INFO();
            return false;
        }

        private static void ReadSourceModeGeometry(DISPLAYCONFIG_MODE_INFO mode, out int width, out int height, out int posX, out int posY)
        {
            if (mode.data == null || mode.data.Length < 20)
            {
                width = 0; height = 0; posX = 0; posY = 0;
                return;
            }
            width = (int)BitConverter.ToUInt32(mode.data, 0);
            height = (int)BitConverter.ToUInt32(mode.data, 4);
            posX = BitConverter.ToInt32(mode.data, 12);
            posY = BitConverter.ToInt32(mode.data, 16);
        }

        private static bool OverlapsExistingSource(List<DISPLAYCONFIG_MODE_INFO> modes, int x, int y, int w, int h)
        {
            if (modes == null || w <= 0 || h <= 0) return false;
            for (int i = 0; i < modes.Count; i++)
            {
                if (modes[i].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) continue;
                int ew, eh, ex, ey;
                ReadSourceModeGeometry(modes[i], out ew, out eh, out ex, out ey);
                if (ew <= 0 || eh <= 0) continue;
                bool disjoint = (x + w <= ex) || (ex + ew <= x) || (y + h <= ey) || (ey + eh <= y);
                if (!disjoint) return true;
            }
            return false;
        }

        private static int GetRightmostEdge(List<DISPLAYCONFIG_MODE_INFO> modes)
        {
            int maxRight = 0;
            if (modes == null) return 0;
            for (int i = 0; i < modes.Count; i++)
            {
                if (modes[i].infoType != DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) continue;
                int ew, eh, ex, ey;
                ReadSourceModeGeometry(modes[i], out ew, out eh, out ex, out ey);
                if (ew > 0 && ex + ew > maxRight)
                {
                    maxRight = ex + ew;
                }
            }
            return maxRight;
        }

        private static void WriteSourceModePosition(ref DISPLAYCONFIG_MODE_INFO mode, int posX, int posY)
        {
            if (mode.data == null || mode.data.Length < 20) return;
            byte[] bx = BitConverter.GetBytes(posX);
            byte[] by = BitConverter.GetBytes(posY);
            Array.Copy(bx, 0, mode.data, 12, 4);
            Array.Copy(by, 0, mode.data, 16, 4);
        }

        private static DISPLAYCONFIG_MODE_INFO CloneMode(DISPLAYCONFIG_MODE_INFO src)
        {
            DISPLAYCONFIG_MODE_INFO copy = src;
            copy.data = new byte[48];
            if (src.data != null)
            {
                Array.Copy(src.data, copy.data, Math.Min(48, src.data.Length));
            }
            return copy;
        }

        private static byte[] ModeToBytes(DISPLAYCONFIG_MODE_INFO mode)
        {
            int size = Marshal.SizeOf(typeof(DISPLAYCONFIG_MODE_INFO));
            byte[] arr = new byte[size];
            IntPtr ptr = Marshal.AllocHGlobal(size);
            try
            {
                Marshal.StructureToPtr(mode, ptr, false);
                Marshal.Copy(ptr, arr, 0, size);
            }
            finally
            {
                Marshal.FreeHGlobal(ptr);
            }
            return arr;
        }

        private static DISPLAYCONFIG_MODE_INFO BytesToMode(byte[] bytes)
        {
            int size = Marshal.SizeOf(typeof(DISPLAYCONFIG_MODE_INFO));
            if (bytes == null || bytes.Length != size)
            {
                throw new InvalidOperationException("Invalid saved mode size.");
            }
            IntPtr ptr = Marshal.AllocHGlobal(size);
            try
            {
                Marshal.Copy(bytes, 0, ptr, size);
                return (DISPLAYCONFIG_MODE_INFO)Marshal.PtrToStructure(ptr, typeof(DISPLAYCONFIG_MODE_INFO));
            }
            finally
            {
                Marshal.FreeHGlobal(ptr);
            }
        }

        private static string MakeAdapterKey(LUID adapterId)
        {
            return adapterId.HighPart.ToString("X8") + ":" + adapterId.LowPart.ToString("X8");
        }

        private static string MakeRuntimeTargetKey(LUID adapterId, uint targetId)
        {
            return MakeAdapterKey(adapterId) + ":" + targetId;
        }

        private static string BuildStableId(DISPLAYCONFIG_TARGET_DEVICE_NAME tn, uint targetId, string friendly)
        {
            if (!string.IsNullOrEmpty(tn.monitorDevicePath))
            {
                return tn.monitorDevicePath;
            }
            return "EDID:" + tn.edidManufactureId.ToString("X4") + ":" + tn.edidProductCodeId.ToString("X4") + ":" + targetId + ":" + friendly;
        }

        private static string BuildFriendlyName(DISPLAYCONFIG_TARGET_DEVICE_NAME tn, string tech, uint targetId)
        {
            if (!string.IsNullOrEmpty(tn.monitorFriendlyDeviceName))
            {
                return tn.monitorFriendlyDeviceName.Trim();
            }
            if (!string.IsNullOrEmpty(tech))
            {
                return tech + " Display " + targetId;
            }
            return "Display " + targetId;
        }

        private static string FormatTechnology(uint outputTech)
        {
            switch (outputTech)
            {
                case 0: return "VGA";
                case 1: return "S-Video";
                case 2: return "Composite";
                case 3: return "Component";
                case 4: return "DVI";
                case 5: return "HDMI";
                case 6: return "LVDS";
                case 8: return "D-JPN";
                case 9: return "SDI";
                case 10: return "DisplayPort";
                case 11: return "DisplayPort (Embedded)";
                case 12: return "UDI";
                case 13: return "UDI (Embedded)";
                case 14: return "SDTV";
                case 15: return "Miracast";
                case 16: return "Virtual";
                case 0x80000000: return "Internal";
                default: return "Display";
            }
        }
    }
}
