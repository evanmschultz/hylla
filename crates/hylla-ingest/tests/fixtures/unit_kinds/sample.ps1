# Declaration constructs a PowerShell script can carry.
function Get-Greeting {
    param([string]$Name)
    "hello $Name"
}

enum Mood {
    Happy
    Calm
}

class Speaker {
    [string]$Name

    Speaker([string]$name) {
        $this.Name = $name
    }

    [string] Speak() {
        return Get-Greeting -Name $this.Name
    }
}

$speaker = [Speaker]::new("world")
Write-Output $speaker.Speak()
