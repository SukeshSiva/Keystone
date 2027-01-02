param([string]$Action)
if ($Action -ne 'clean') { exit 0 }

$link = "$(Get-Clipboard -Raw)".Trim()
if ($link -notmatch '^https?://\S+$') {
    'Copy a link first'
    exit 1
}

$settings = Get-Content $env:KEYSTONE_SETTINGS -Raw | ConvertFrom-Json
$names = @('utm_*', 'fbclid', 'gclid', 'dclid', 'msclkid', 'igsh', 'igshid', 'mc_cid', 'mc_eid', 'si', 'ref_src')
$names += "$($settings.extra)".Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ }

$address, $anchor = $link -split '#', 2
$page, $query = $address -split '\?', 2
$parts = @("$query".Split('&') | Where-Object { $_ })
$kept = @($parts | Where-Object {
    $name = $_.Split('=')[0]
    -not ($names | Where-Object { $name -like $_ })
})

$clean = $page
if ($kept) { $clean += '?' + ($kept -join '&') }
if ($anchor) { $clean += '#' + $anchor }
Set-Clipboard $clean

$gone = $parts.Count - $kept.Count
if ($gone) { "Took out $gone. The clean link is copied" } else { 'It was clean already' }
