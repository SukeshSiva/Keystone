# Keystone starts this with the id of the action, and waits until it ends.
param([string]$Action)

$settings = Get-Content $env:KEYSTONE_SETTINGS -Raw | ConvertFrom-Json

switch ($Action) {
    'hello' {
        # The last line is shown in Keystone.
        "Hello, $($settings.who)!"
    }
}
