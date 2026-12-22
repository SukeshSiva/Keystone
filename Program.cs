using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

namespace MonitorToggle
{
    static class Program
    {
        private const string SingleInstanceMutexName = @"Local\Keystone_SingleInstance_v1";
        private const string ShowSettingsMessageName = "Keystone_ShowSettings_v1";
        private const string HyperToggleMessageName = "Keystone_HyperToggle_v1";
        private const string AwakeToggleMessageName = "Keystone_AwakeToggle_v1";
        private static readonly IntPtr HWND_BROADCAST = new IntPtr(0xFFFF);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern uint RegisterWindowMessage(string lpString);

        [DllImport("user32.dll")]
        private static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool SetProcessDPIAware();

        [DllImport("kernel32.dll")]
        private static extern bool AttachConsole(int dwProcessId);

        [STAThread]
        static void Main(string[] args)
        {
            try { SetProcessDPIAware(); } catch { }

            bool startTray = false;
            bool cliToggle = false;
            bool cliOn = false;
            bool cliOff = false;
            bool cliList = false;
            bool cliListPresets = false;
            bool cliCycle = false;
            bool cliHyperOn = false;
            bool cliHyperOff = false;
            bool cliHyperToggle = false;
            bool cliAwakeOn = false;
            bool cliAwakeOff = false;
            bool cliAwakeToggle = false;
            string cliPreset = null;
            string cliLaunch = null;

            if (args != null)
            {
                for (int i = 0; i < args.Length; i++)
                {
                    string raw = args[i] ?? "";
                    string a = raw.Trim().ToLowerInvariant();
                    if (a == "--tray" || a == "-tray") startTray = true;
                    else if (a == "--toggle") cliToggle = true;
                    else if (a == "--on") cliOn = true;
                    else if (a == "--off") cliOff = true;
                    else if (a == "--list") cliList = true;
                    else if (a == "--list-presets") cliListPresets = true;
                    else if (a == "--cycle") cliCycle = true;
                    else if (a == "--hyper-on") cliHyperOn = true;
                    else if (a == "--hyper-off") cliHyperOff = true;
                    else if (a == "--hyper-toggle") cliHyperToggle = true;
                    else if (a == "--awake" || a == "--awake-on") cliAwakeOn = true;
                    else if (a == "--awake-off") cliAwakeOff = true;
                    else if (a == "--awake-toggle") cliAwakeToggle = true;
                    else if (a == "--preset" && i + 1 < args.Length)
                    {
                        cliPreset = args[++i];
                    }
                    else if (raw.StartsWith("--preset=", StringComparison.OrdinalIgnoreCase))
                    {
                        cliPreset = raw.Substring("--preset=".Length);
                    }
                    else if (a == "--launch" && i + 1 < args.Length)
                    {
                        cliLaunch = args[++i];
                    }
                    else if (raw.StartsWith("--launch=", StringComparison.OrdinalIgnoreCase))
                    {
                        cliLaunch = raw.Substring("--launch=".Length);
                    }
                }
            }

            bool isFirstRun;
            AppConfig config = AppConfig.Load(out isFirstRun);

            if (cliList)
            {
                AttachConsole(-1);
                List<MonitorInfo> mons = DisplayManager.GetMonitors(config, false);
                Console.WriteLine("Keystone - Detected Displays:");
                for (int i = 0; i < mons.Count; i++)
                {
                    string check = config.IsSelected(mons[i].StableId) ? "[x]" : "[ ]";
                    Console.WriteLine("  " + check + " " + mons[i].DisplaySummary);
                    Console.WriteLine("      ID: " + mons[i].StableId);
                }
                return;
            }

            if (cliListPresets)
            {
                AttachConsole(-1);
                Console.WriteLine("Keystone - Saved Presets:");
                if (config.Presets == null || config.Presets.Count == 0)
                {
                    Console.WriteLine("  (none)");
                    return;
                }
                for (int i = 0; i < config.Presets.Count; i++)
                {
                    DisplayPreset p = config.Presets[i];
                    string hk = p.HotkeyVirtualKey != 0 ? AppConfig.FormatHotkey(p.HotkeyModifiers, p.HotkeyVirtualKey) : "-";
                    Console.WriteLine("  - " + p.Name + " [Cycle=" + p.IncludeInCycle + ", Key=" + hk + "]");
                    Console.WriteLine("      " + DisplayManager.BuildPresetSummary(config, p));
                }
                return;
            }

            if (cliPreset != null)
            {
                AttachConsole(-1);
                DisplayPreset preset = config.FindPresetByIdOrName(cliPreset);
                if (preset == null)
                {
                    Console.WriteLine("Preset not found: " + cliPreset);
                    Environment.ExitCode = 1;
                    return;
                }
                DisplayActionResult res = DisplayManager.ApplyPreset(config, preset);
                Console.WriteLine(res.Message);
                Environment.ExitCode = res.Success ? 0 : 1;
                return;
            }

            if (cliLaunch != null)
            {
                AttachConsole(-1);
                AppShortcut item = config.FindAppShortcutByIdOrName(cliLaunch);
                if (item == null)
                {
                    Console.WriteLine("App shortcut not found: " + cliLaunch);
                    Environment.ExitCode = 1;
                    return;
                }
                string msg;
                bool ok = MainForm.ExecuteAppShortcut(item, out msg);
                Console.WriteLine(msg);
                Environment.ExitCode = ok ? 0 : 1;
                return;
            }

            if (cliCycle)
            {
                AttachConsole(-1);
                DisplayActionResult res = DisplayManager.CyclePreset(config);
                Console.WriteLine(res.Message);
                Environment.ExitCode = res.Success ? 0 : 1;
                return;
            }

            if (cliToggle || cliOn || cliOff)
            {
                DisplayActionResult res;
                if (cliToggle) res = DisplayManager.ToggleMonitors(config, config.SelectedMonitorIds);
                else res = DisplayManager.SetMonitorsEnabled(config, config.SelectedMonitorIds, cliOn);
                AttachConsole(-1);
                Console.WriteLine(res.Message);
                Environment.ExitCode = res.Success ? 0 : 1;
                return;
            }

            uint showMsg = RegisterWindowMessage(ShowSettingsMessageName);
            uint hyperMsg = RegisterWindowMessage(HyperToggleMessageName);
            uint awakeMsg = RegisterWindowMessage(AwakeToggleMessageName);

            if (cliAwakeOn || cliAwakeOff || cliAwakeToggle)
            {
                AttachConsole(-1);
                if (cliAwakeOn) config.KeepAwakeAlwaysOn = true;
                else if (cliAwakeOff) config.KeepAwakeAlwaysOn = false;
                else config.KeepAwakeAlwaysOn = !config.KeepAwakeAlwaysOn;
                try { config.Save(); } catch { }
                if (awakeMsg != 0)
                {
                    PostMessage(HWND_BROADCAST, awakeMsg, new IntPtr(config.KeepAwakeAlwaysOn ? 1 : 0), IntPtr.Zero);
                }
                Console.WriteLine("Keep Awake: " + (config.KeepAwakeAlwaysOn ? "Always Awake" : "Off"));
                return;
            }

            if (cliHyperOn || cliHyperOff || cliHyperToggle)
            {
                AttachConsole(-1);
                if (cliHyperOn) config.HyperKeyEnabled = true;
                else if (cliHyperOff) config.HyperKeyEnabled = false;
                else config.HyperKeyEnabled = !config.HyperKeyEnabled;
                try { config.Save(); } catch { }
                if (hyperMsg != 0)
                {
                    PostMessage(HWND_BROADCAST, hyperMsg, new IntPtr(config.HyperKeyEnabled ? 1 : 0), IntPtr.Zero);
                }
                Console.WriteLine("Hyper Key: " + (config.HyperKeyEnabled ? "Enabled" : "Disabled"));
                return;
            }

            bool createdNew;
            using (Mutex mutex = new Mutex(true, SingleInstanceMutexName, out createdNew))
            {
                if (!createdNew)
                {
                    if (!startTray && showMsg != 0)
                    {
                        PostMessage(HWND_BROADCAST, showMsg, IntPtr.Zero, IntPtr.Zero);
                    }
                    return;
                }

                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);

                bool minimize = startTray && !isFirstRun;
                Application.Run(new MainForm(config, minimize, showMsg, hyperMsg, awakeMsg));
            }
        }
    }
}
