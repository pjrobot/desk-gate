# fish completion for desk-gate. Installed as
# share/fish/vendor_completions.d/desk-gate.fish, or: desk-gate completions fish
complete -c desk-gate -f
complete -c desk-gate -n __fish_use_subcommand -s h -l help -d 'Show help'
complete -c desk-gate -n __fish_use_subcommand -s V -l version -d 'Print the version'
complete -c desk-gate -n __fish_use_subcommand -a status -d 'Allowed or blocked, since when, and why'
complete -c desk-gate -n __fish_use_subcommand -a allow -d 'Let the clients in now, even while the desk is in use'
complete -c desk-gate -n __fish_use_subcommand -a block -d 'Keep the clients out, even when idle or locked'
complete -c desk-gate -n __fish_use_subcommand -a auto -d 'Drop the override'
complete -c desk-gate -n __fish_use_subcommand -a daemon -d 'Decide and enforce; what desk-gate.service runs'
complete -c desk-gate -n __fish_use_subcommand -a agent -d 'Report idle to the daemon; what desk-gate-agent.service runs'
complete -c desk-gate -n __fish_use_subcommand -a load -d '(Re)load the firewall table, with the clients blocked'
complete -c desk-gate -n __fish_use_subcommand -a close -d 'Shut the gate now'
complete -c desk-gate -n __fish_use_subcommand -a probe -d 'Show what desk-gate can read on this machine'
complete -c desk-gate -n __fish_use_subcommand -a migrate-config -d 'Write desk-gate 0.1\'s desk-gate.conf as desk-gate.toml'
complete -c desk-gate -n __fish_use_subcommand -a completions -d 'Print the completion script for a shell'
complete -c desk-gate -n __fish_use_subcommand -a help -d 'The list of commands, or one command in full'
complete -c desk-gate -n __fish_use_subcommand -a version -d 'Print the version'

complete -c desk-gate -n '__fish_seen_subcommand_from status' -l json -d 'Print the status as JSON'
complete -c desk-gate -n '__fish_seen_subcommand_from allow block' -a '30min 1hour 2hours 4hours 8hours' -d Duration
complete -c desk-gate -n '__fish_seen_subcommand_from migrate-config' -l from -r -F -d 'The old desk-gate.conf'
complete -c desk-gate -n '__fish_seen_subcommand_from migrate-config' -l to -r -F -d 'The new desk-gate.toml, or - to print it'
complete -c desk-gate -n '__fish_seen_subcommand_from migrate-config' -l force -d 'Replace an existing file'
complete -c desk-gate -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'
complete -c desk-gate -n '__fish_seen_subcommand_from help' -a 'status allow block auto daemon agent load close probe migrate-config completions version'
