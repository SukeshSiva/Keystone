using System;
using System.Runtime.InteropServices;

namespace MonitorToggle
{
    public enum KeepAwakeMode
    {
        Off = 0,
        Indefinite = 1,
        Timed = 2
    }

    public sealed class KeepAwakeEngine : IDisposable
    {
        private const uint ES_CONTINUOUS = 0x80000000;
        private const uint ES_SYSTEM_REQUIRED = 0x00000001;
        private const uint ES_DISPLAY_REQUIRED = 0x00000002;

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern uint SetThreadExecutionState(uint esFlags);

        private readonly AppConfig _config;
        private KeepAwakeMode _mode = KeepAwakeMode.Off;
        private DateTime _expiresUtc = DateTime.MinValue;

        public KeepAwakeMode Mode { get { return _mode; } }
        public bool IsActive { get { return _mode != KeepAwakeMode.Off; } }
        public DateTime ExpiresUtc { get { return _expiresUtc; } }

        public KeepAwakeEngine(AppConfig config)
        {
            _config = config;
            if (_config.KeepAwakeAlwaysOn)
            {
                SetIndefinite(false);
            }
            AppDomain.CurrentDomain.ProcessExit += OnProcessExit;
        }

        private void OnProcessExit(object sender, EventArgs e)
        {
            ApplyState(false);
        }

        public void SetOff(bool persist = true)
        {
            _mode = KeepAwakeMode.Off;
            _expiresUtc = DateTime.MinValue;
            ApplyState(false);
            if (persist) { _config.KeepAwakeAlwaysOn = false; try { _config.Save(); } catch { } }
        }

        public void SetIndefinite(bool persist = true)
        {
            _mode = KeepAwakeMode.Indefinite;
            _expiresUtc = DateTime.MinValue;
            ApplyState(true);
            if (persist) { _config.KeepAwakeAlwaysOn = true; try { _config.Save(); } catch { } }
        }

        public void SetTimed(TimeSpan duration)
        {
            _mode = KeepAwakeMode.Timed;
            _expiresUtc = DateTime.UtcNow.Add(duration);
            ApplyState(true);
            _config.KeepAwakeAlwaysOn = false;
            try { _config.Save(); } catch { }
        }

        public void Reapply()
        {
            ApplyState(IsActive);
        }

        // Returns true if a timed session just expired
        public bool CheckExpiry()
        {
            if (_mode == KeepAwakeMode.Timed && DateTime.UtcNow >= _expiresUtc)
            {
                SetOff(true);
                return true;
            }
            return false;
        }

        public string GetStatusText()
        {
            if (_mode == KeepAwakeMode.Off) return "Awake: Off";
            if (_mode == KeepAwakeMode.Indefinite)
                return _config.KeepAwakeKeepScreenOn ? "Always Awake" : "Awake (Screen OK)";

            TimeSpan rem = _expiresUtc - DateTime.UtcNow;
            if (rem.TotalSeconds <= 0) return "Awake: Off";
            if (rem.TotalHours >= 1.0)
                return string.Format("Awake ({0}h {1:D2}m)", (int)rem.TotalHours, rem.Minutes);
            if (rem.TotalMinutes >= 1.0)
                return string.Format("Awake ({0}m {1:D2}s)", (int)rem.TotalMinutes, rem.Seconds);
            return string.Format("Awake ({0}s)", Math.Max(1, (int)rem.TotalSeconds));
        }

        private void ApplyState(bool active)
        {
            try
            {
                if (!active)
                {
                    SetThreadExecutionState(ES_CONTINUOUS);
                }
                else
                {
                    uint flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
                    if (_config.KeepAwakeKeepScreenOn) flags |= ES_DISPLAY_REQUIRED;
                    SetThreadExecutionState(flags);
                }
            }
            catch { }
        }

        public void Dispose()
        {
            AppDomain.CurrentDomain.ProcessExit -= OnProcessExit;
            ApplyState(false);
        }
    }
}
