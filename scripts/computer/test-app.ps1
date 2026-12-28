# A window for check.py that writes every click, scroll and text change to a JSON file.
param([string]$Out)
Add-Type -AssemblyName System.Windows.Forms
$script:state = @{ clicks = 0; right = 0; text = ''; scroll = 0 }
function Save { [IO.File]::WriteAllText($Out, ($script:state | ConvertTo-Json -Compress)) }
$form = New-Object Windows.Forms.Form -Property @{ Text = 'Trial App'; Width = 500; Height = 400; StartPosition = 'Manual'; Left = 80; Top = 80 }
$button = New-Object Windows.Forms.Button -Property @{ Text = 'Count me'; Left = 10; Top = 10; Width = 200 }
$button.Add_Click({ $script:state.clicks++; Save })
$button.Add_MouseUp({ if ($_.Button -eq 'Right') { $script:state.right++; Save } })
$notes = New-Object Windows.Forms.TextBox -Property @{ Left = 10; Top = 50; Width = 400; AccessibleName = 'Notes' }
# PowerShell's text boxes leave Ctrl+A to the app.
$notes.Add_KeyDown({ if ($_.Control -and $_.KeyCode -eq 'A') { $notes.SelectAll(); $_.SuppressKeyPress = $true } })
$notes.Add_TextChanged({ $script:state.text = $notes.Text; Save })
$rows = New-Object Windows.Forms.TextBox -Property @{
  Left = 10; Top = 90; Width = 400; Height = 240; Multiline = $true; ScrollBars = 'Vertical'; ReadOnly = $true
  AccessibleName = 'Rows'; Text = ((0..200 | ForEach-Object { "Row $_" }) -join "`r`n")
}
# A text box has no scroll event, so look at its first visible line.
$timer = New-Object Windows.Forms.Timer -Property @{ Interval = 200 }
$timer.Add_Tick({
  $line = $rows.GetLineFromCharIndex($rows.GetCharIndexFromPosition((New-Object Drawing.Point 2, 2)))
  if ($line -ne $script:state.scroll) { $script:state.scroll = $line; Save }
})
$timer.Start()
$form.Controls.AddRange(@($button, $notes, $rows))
$form.Add_Shown({ $notes.Focus(); Save })
[Windows.Forms.Application]::Run($form)
