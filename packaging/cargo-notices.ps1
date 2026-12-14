param(
    [Parameter(Mandatory)] [object[]]$Packages,
    [Parameter(Mandatory)] [string]$Path
)
$ErrorActionPreference = 'Stop'

# Share identical texts while keeping every package, version and source filename.
$groups = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
foreach ($package in $Packages) {
    if ($package.name -eq 'forby') { continue }
    $directory = Split-Path -LiteralPath $package.manifest_path
    $licenses = Get-ChildItem -LiteralPath $directory -File | Where-Object Name -Match '^(COPYING|LICENSE|NOTICE)'
    foreach ($license in $licenses) {
        $text = [IO.File]::ReadAllText($license.FullName).Replace("`r`n", "`n")
        if (-not $groups.Contains($text)) {
            $groups.Add($text, [Collections.Generic.List[string]]::new())
        }
        $groups[$text].Add("$($package.name) $($package.version) / $($license.Name)")
    }
}

$writer = [IO.File]::AppendText($Path)
try {
    foreach ($group in $groups.GetEnumerator()) {
        $writer.WriteLine()
        $writer.WriteLine($group.Value -join "`n")
        $writer.WriteLine()
        $writer.WriteLine($group.Key)
    }
} finally {
    $writer.Dispose()
}
