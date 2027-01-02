# With "background": true, Keystone starts this when the plugin is turned on and ends it when
# it is turned off. It starts again by itself when a setting changes.
param([string]$Action)
if ($Action -ne 'background') { exit 0 }

$settings = Get-Content $env:KEYSTONE_SETTINGS -Raw | ConvertFrom-Json

while ($true) {
    $next = (Get-Date).AddMinutes($settings.minutes)
    # The first line of this file is shown on the page of the plugin.
    Set-Content "$env:KEYSTONE_DATA\status.txt" "Next break at $($next.ToString('HH:mm'))" -Encoding UTF8
    Start-Sleep -Seconds ($settings.minutes * 60)
    # Everything Keystone can do from a command line is there for plugins too.
    & $env:KEYSTONE_EXE --notify 'Time for a break' $settings.text
}
