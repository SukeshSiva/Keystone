using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace MonitorToggle
{
    public class HyperKeyStatus
    {
        public bool Enabled { get; set; }
        public bool IsPaused { get; set; }
        public string Reason { get; set; }
        public string ForegroundExe { get; set; }

        public HyperKeyStatus()
        {
            Reason = "Active";
            ForegroundExe = "";
        }
    }

    public sealed class HyperKeyEngine : IDisposable
    {
        private const int WH_KEYBOARD_LL = 13;
        private const int WM_KEYDOWN = 0x0100;
        private const int WM_KEYUP = 0x0101;
        private const int WM_SYSKEYDOWN = 0x0104;
        private const int WM_SYSKEYUP = 0x0105;

        private const int VK_CAPITAL = 0x14;
        private const int VK_ESCAPE = 0x1B;
        private const int VK_LSHIFT = 0xA0;
        private const int VK_LCONTROL = 0xA2;
        private const int VK_LMENU = 0xA4;
        private const int VK_LWIN = 0x5B;

        private const uint INPUT_KEYBOARD = 1;
        private const uint KEYEVENTF_EXTENDEDKEY = 0x0001;
        private const uint KEYEVENTF_KEYUP = 0x0002;
        private const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;
        private const uint MONITOR_DEFAULTTONEAREST = 0x00000002;

        // Magic marker stamped on our synthetic SendInput events to prevent recursion
        private static readonly IntPtr SelfMarker = new IntPtr(0x4B455953); // "KEYS"

        private delegate IntPtr LowLevelKeyboardProc(int nCode, IntPtr wParam, IntPtr lParam);

        [StructLayout(LayoutKind.Sequential)]
        private struct KBDLLHOOKSTRUCT
        {
            public uint vkCode;
            public uint scanCode;
            public uint flags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct INPUT
        {
            public uint type;
            public InputUnion u;
        }

        [StructLayout(LayoutKind.Explicit)]
        private struct InputUnion
        {
            [FieldOffset(0)] public MOUSEINPUT mi;
            [FieldOffset(0)] public KEYBDINPUT ki;
            [FieldOffset(0)] public HARDWAREINPUT hi;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct MOUSEINPUT
        {
            public int dx;
            public int dy;
            public uint mouseData;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT
        {
            public ushort wVk;
            public ushort wScan;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct HARDWAREINPUT
        {
            public uint uMsg;
            public ushort wParamL;
            public ushort wParamH;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct RECT
        {
            public int Left;
            public int Top;
            public int Right;
            public int Bottom;
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Auto)]
        private struct MONITORINFO
        {
            public int cbSize;
            public RECT rcMonitor;
            public RECT rcWork;
            public uint dwFlags;
        }

        [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
        private static extern IntPtr SetWindowsHookEx(int idHook, LowLevelKeyboardProc lpfn, IntPtr hMod, uint dwThreadId);

        [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
        private static extern bool UnhookWindowsHookEx(IntPtr hhk);

        [DllImport("user32.dll", CharSet = CharSet.Auto, SetLastError = true)]
        private static extern IntPtr CallNextHookEx(IntPtr hhk, int nCode, IntPtr wParam, IntPtr lParam);

        [DllImport("kernel32.dll", CharSet = CharSet.Auto, SetLastError = true)]
        private static extern IntPtr GetModuleHandle(string lpModuleName);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

        [DllImport("user32.dll")]
        private static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

        [DllImport("user32.dll")]
        private static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

        [DllImport("user32.dll", CharSet = CharSet.Auto)]
        private static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

        [DllImport("user32.dll")]
        private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint dwFlags);

        [DllImport("user32.dll", CharSet = CharSet.Auto)]
        private static extern bool GetMonitorInfo(IntPtr hMonitor, ref MONITORINFO lpmi);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool QueryFullProcessImageName(IntPtr hProcess, int dwFlags, StringBuilder lpExeName, ref int lpdwSize);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr hObject);

        private readonly AppConfig _config;
        private readonly LowLevelKeyboardProc _proc;
        private IntPtr _hookId = IntPtr.Zero;
        private readonly uint _ownPid;

        private bool _capsHeld;
        private bool _hyperDown;
        private bool _capsUsedAsHyper;
        private long _capsDownTimestamp;
        private ushort[] _activeHyperVks = new ushort[0];
        private HashSet<string> _excludedSet = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        public event Action<HyperKeyStatus> StatusChanged;

        public bool IsHookInstalled
        {
            get { return _hookId != IntPtr.Zero; }
        }

        public HyperKeyEngine(AppConfig config)
        {
            _config = config;
            _proc = HookCallback;
            _ownPid = (uint)Process.GetCurrentProcess().Id;
            ReloadExclusions();
            AppDomain.CurrentDomain.ProcessExit += OnProcessExit;
        }

        private void OnProcessExit(object sender, EventArgs e)
        {
            ReleaseHyperIfHeld();
            Stop();
        }

        public void ReloadExclusions()
        {
            HashSet<string> set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            if (_config.HyperKeyExcludedApps != null)
            {
                for (int i = 0; i < _config.HyperKeyExcludedApps.Count; i++)
                {
                    string norm = NormalizeExeName(_config.HyperKeyExcludedApps[i]);
                    if (!string.IsNullOrEmpty(norm))
                    {
                        set.Add(norm);
                    }
                }
            }
            _excludedSet = set;
        }

        public static string NormalizeExeName(string raw)
        {
            if (string.IsNullOrWhiteSpace(raw)) return "";
            string name = raw.Trim();
            try
            {
                if (name.IndexOf('\\') >= 0 || name.IndexOf('/') >= 0)
                {
                    name = Path.GetFileName(name);
                }
            }
            catch { }
            if (!name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            {
                name = name + ".exe";
            }
            return name.ToLowerInvariant();
        }

        public void SyncWithConfig()
        {
            ReloadExclusions();
            if (_config.HyperKeyEnabled)
            {
                Start();
            }
            else
            {
                Stop();
            }
            RaiseStatusChanged();
        }

        public void Start()
        {
            if (_hookId != IntPtr.Zero) return;
            using (Process curProcess = Process.GetCurrentProcess())
            using (ProcessModule curModule = curProcess.MainModule)
            {
                _hookId = SetWindowsHookEx(WH_KEYBOARD_LL, _proc, GetModuleHandle(curModule.ModuleName), 0);
            }
        }

        public void Stop()
        {
            ReleaseHyperIfHeld();
            _capsHeld = false;
            _capsUsedAsHyper = false;
            if (_hookId != IntPtr.Zero)
            {
                try { UnhookWindowsHookEx(_hookId); } catch { }
                _hookId = IntPtr.Zero;
            }
        }

        public HyperKeyStatus GetCurrentStatus()
        {
            HyperKeyStatus st = new HyperKeyStatus();
            st.Enabled = _config.HyperKeyEnabled;
            if (!_config.HyperKeyEnabled)
            {
                st.IsPaused = true;
                st.Reason = "Disabled";
                return st;
            }

            string exe;
            bool isFs;
            string bypassReason = CheckBypassForForeground(out exe, out isFs);
            st.ForegroundExe = exe;
            if (bypassReason != null)
            {
                st.IsPaused = true;
                st.Reason = bypassReason;
            }
            else
            {
                st.IsPaused = false;
                st.Reason = _hookId != IntPtr.Zero ? "Active" : "Hook failed";
            }
            return st;
        }

        private void RaiseStatusChanged()
        {
            Action<HyperKeyStatus> h = StatusChanged;
            if (h != null)
            {
                try { h(GetCurrentStatus()); } catch { }
            }
        }

        private string CheckBypassForForeground(out string exeName, out bool isFullscreen)
        {
            exeName = "";
            isFullscreen = false;

            IntPtr hwnd = GetForegroundWindow();
            if (hwnd == IntPtr.Zero) return null;

            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            if (pid == 0 || pid == _ownPid) return null;

            exeName = GetProcessExeName(pid);
            if (!string.IsNullOrEmpty(exeName))
            {
                string norm = exeName.ToLowerInvariant();
                if (_excludedSet.Contains(norm))
                {
                    return "Excluded: " + exeName;
                }
            }

            if (_config.HyperKeyPauseInFullscreen && IsWindowFullscreen(hwnd))
            {
                isFullscreen = true;
                return "Fullscreen: " + (string.IsNullOrEmpty(exeName) ? "App" : exeName);
            }

            return null;
        }

        private static string GetProcessExeName(uint pid)
        {
            IntPtr hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
            if (hProc == IntPtr.Zero) return "";
            try
            {
                StringBuilder sb = new StringBuilder(512);
                int size = sb.Capacity;
                if (QueryFullProcessImageName(hProc, 0, sb, ref size))
                {
                    return Path.GetFileName(sb.ToString());
                }
                return "";
            }
            catch
            {
                return "";
            }
            finally
            {
                CloseHandle(hProc);
            }
        }

        private static bool IsWindowFullscreen(IntPtr hwnd)
        {
            try
            {
                StringBuilder cls = new StringBuilder(64);
                GetClassName(hwnd, cls, cls.Capacity);
                string className = cls.ToString();
                if (className == "Progman" || className == "WorkerW" ||
                    className == "Shell_TrayWnd" || className == "Shell_SecondaryTrayWnd")
                {
                    return false;
                }

                RECT winRect;
                if (!GetWindowRect(hwnd, out winRect)) return false;

                IntPtr hMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if (hMon == IntPtr.Zero) return false;

                MONITORINFO mi = new MONITORINFO();
                mi.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
                if (!GetMonitorInfo(hMon, ref mi)) return false;

                return winRect.Left <= mi.rcMonitor.Left &&
                       winRect.Top <= mi.rcMonitor.Top &&
                       winRect.Right >= mi.rcMonitor.Right &&
                       winRect.Bottom >= mi.rcMonitor.Bottom;
            }
            catch
            {
                return false;
            }
        }

        private IntPtr HookCallback(int nCode, IntPtr wParam, IntPtr lParam)
        {
            if (nCode >= 0 && _config.HyperKeyEnabled)
            {
                int msg = wParam.ToInt32();
                bool isDown = (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN);
                bool isUp = (msg == WM_KEYUP || msg == WM_SYSKEYUP);

                if (isDown || isUp)
                {
                    KBDLLHOOKSTRUCT kb = (KBDLLHOOKSTRUCT)Marshal.PtrToStructure(lParam, typeof(KBDLLHOOKSTRUCT));

                    // Always ignore our own synthetic SendInput events
                    if (kb.dwExtraInfo == SelfMarker)
                    {
                        return CallNextHookEx(_hookId, nCode, wParam, lParam);
                    }

                    if (kb.vkCode == VK_CAPITAL)
                    {
                        if (isDown)
                        {
                            if (_capsHeld)
                            {
                                // Ignore auto-repeat while CapsLock is held down
                                return (IntPtr)1;
                            }

                            string exe;
                            bool isFs;
                            string bypass = CheckBypassForForeground(out exe, out isFs);
                            if (bypass != null)
                            {
                                // Game or excluded app focused: pass CapsLock through completely untouched
                                return CallNextHookEx(_hookId, nCode, wParam, lParam);
                            }

                            _capsHeld = true;
                            _capsUsedAsHyper = false;
                            _hyperDown = false;
                            _capsDownTimestamp = Stopwatch.GetTimestamp();
                            return (IntPtr)1;
                        }
                        else // isUp
                        {
                            if (!_capsHeld)
                            {
                                return CallNextHookEx(_hookId, nCode, wParam, lParam);
                            }

                            _capsHeld = false;
                            if (_hyperDown)
                            {
                                SendHyperModifiers(false);
                                _hyperDown = false;
                            }
                            else if (!_capsUsedAsHyper)
                            {
                                double elapsedMs = (Stopwatch.GetTimestamp() - _capsDownTimestamp) * 1000.0 / Stopwatch.Frequency;
                                int timeout = _config.HyperKeyTapTimeoutMs;
                                if (timeout < 80) timeout = 80;
                                if (timeout > 800) timeout = 800;

                                if (elapsedMs <= timeout)
                                {
                                    SendTapAction();
                                }
                            }
                            _capsUsedAsHyper = false;
                            return (IntPtr)1;
                        }
                    }
                    else if (_capsHeld && isDown)
                    {
                        // User pressed another key while holding CapsLock -> engage Hyper immediately
                        if (!_hyperDown)
                        {
                            string exe;
                            bool isFs;
                            if (CheckBypassForForeground(out exe, out isFs) != null)
                            {
                                // Switched to an excluded/fullscreen app mid-hold: abort cleanly
                                _capsHeld = false;
                                _capsUsedAsHyper = false;
                                return CallNextHookEx(_hookId, nCode, wParam, lParam);
                            }

                            _capsUsedAsHyper = true;
                            _hyperDown = true;
                            SendHyperModifiers(true);
                        }
                    }
                }
            }

            return CallNextHookEx(_hookId, nCode, wParam, lParam);
        }

        private void ReleaseHyperIfHeld()
        {
            if (_hyperDown)
            {
                _hyperDown = false;
                SendHyperModifiers(false);
            }
        }

        private static INPUT MakeKeyInput(ushort vk, bool keyUp, bool extended)
        {
            INPUT inp = new INPUT();
            inp.type = INPUT_KEYBOARD;
            inp.u.ki.wVk = vk;
            inp.u.ki.wScan = 0;
            uint flags = 0;
            if (extended) flags |= KEYEVENTF_EXTENDEDKEY;
            if (keyUp) flags |= KEYEVENTF_KEYUP;
            inp.u.ki.dwFlags = flags;
            inp.u.ki.time = 0;
            inp.u.ki.dwExtraInfo = SelfMarker;
            return inp;
        }

        private ushort[] BuildConfiguredHyperVks()
        {
            List<ushort> list = new List<ushort>(4);
            if (_config.HyperKeyModCtrl) list.Add(VK_LCONTROL);
            if (_config.HyperKeyModAlt) list.Add(VK_LMENU);
            if (_config.HyperKeyModShift) list.Add(VK_LSHIFT);
            if (_config.HyperKeyModWin) list.Add(VK_LWIN);
            return list.ToArray();
        }

        private void SendHyperModifiers(bool down)
        {
            if (down)
            {
                ushort[] vks = BuildConfiguredHyperVks();
                _activeHyperVks = vks;
                if (vks.Length == 0) return;
                INPUT[] inputs = new INPUT[vks.Length];
                for (int i = 0; i < vks.Length; i++)
                {
                    inputs[i] = MakeKeyInput(vks[i], false, vks[i] == VK_LWIN);
                }
                SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
            }
            else
            {
                ushort[] vks = _activeHyperVks;
                _activeHyperVks = new ushort[0];
                if (vks == null || vks.Length == 0) return;
                INPUT[] inputs = new INPUT[vks.Length];
                for (int i = 0; i < vks.Length; i++)
                {
                    ushort vk = vks[vks.Length - 1 - i];
                    inputs[i] = MakeKeyInput(vk, true, vk == VK_LWIN);
                }
                SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
            }
        }

        private void SendTapAction()
        {
            string action = (_config.HyperKeyTapAction ?? "CapsLock").Trim();
            ushort vk;
            if (string.Equals(action, "None", StringComparison.OrdinalIgnoreCase)) return;
            else if (string.Equals(action, "Escape", StringComparison.OrdinalIgnoreCase)) vk = VK_ESCAPE;
            else vk = VK_CAPITAL;

            INPUT[] inputs = new INPUT[]
            {
                MakeKeyInput(vk, false, false),
                MakeKeyInput(vk, true, false)
            };
            SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
        }

        public void Dispose()
        {
            AppDomain.CurrentDomain.ProcessExit -= OnProcessExit;
            Stop();
        }
    }
}
