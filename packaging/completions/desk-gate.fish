# fish completion for desk-gate. Installed as
# share/fish/vendor_completions.d/desk-gate.fish, or: desk-gate completions fish
complete -c desk-gate -f
complete -c desk-gate -n __fish_use_subcommand -s h -l help -d 'Show help'
complete -c desk-gate -n __fish_use_subcommand -s V -l version -d 'Print the version'
complete -c desk-gate -n __fish_use_subcommand -a status -d 'Allowed or blocked, since when, and why'
complete -c desk-gate -n __fish_use_subcommand -a allow -d 'Let the clients in now, even while the desk is in use'
complete -c desk-gate -n __fish_use_subcommand -a block -d 'Keep the clients out, even when idle or locked'
complete -c desk-gate -n __fish_use_subcommand -a auto -d 'Drop the override'
complete -c desk-gate -n __fish_use_subcommand -a config -d 'Show or change who is gated, on which ports, and when'
complete -c desk-gate -n __fish_use_subcommand -a check -d 'Look for what keeps a gated client from its answer'
complete -c desk-gate -n __fish_use_subcommand -a daemon -d 'Decide and enforce; what desk-gate.service runs'
complete -c desk-gate -n __fish_use_subcommand -a agent -d 'Report idle to the daemon; what desk-gate-agent.service runs'
complete -c desk-gate -n __fish_use_subcommand -a load -d '(Re)load the firewall table, with the clients blocked'
complete -c desk-gate -n __fish_use_subcommand -a close -d 'Shut the gate now'
complete -c desk-gate -n __fish_use_subcommand -a probe -d 'Show what desk-gate can read on this machine'
complete -c desk-gate -n __fish_use_subcommand -a completions -d 'Print the completion script for a shell'
complete -c desk-gate -n __fish_use_subcommand -a help -d 'The list of commands, or one command in full'
complete -c desk-gate -n __fish_use_subcommand -a version -d 'Print the version'

complete -c desk-gate -n '__fish_seen_subcommand_from status' -l json -d 'Print the status as JSON'
complete -c desk-gate -n '__fish_seen_subcommand_from allow block' -a '30min 1hour 2hours 4hours 8hours' -d Duration
complete -c desk-gate -n '__fish_seen_subcommand_from config; and not __fish_seen_subcommand_from get add remove label unlabel set' -a 'get add remove label unlabel set'
complete -c desk-gate -n '__fish_seen_subcommand_from config; and __fish_seen_subcommand_from get add remove; and not __fish_seen_subcommand_from sources users ports' -a 'sources users ports'
complete -c desk-gate -n '__fish_seen_subcommand_from config; and __fish_seen_subcommand_from get set; and not __fish_seen_subcommand_from idle_minutes drain_seconds min_mem_available_mib gpu_reset_cooldown_minutes' -a 'idle_minutes drain_seconds min_mem_available_mib gpu_reset_cooldown_minutes'
complete -c desk-gate -n '__fish_seen_subcommand_from check' -l json -d 'Print the findings as JSON'
complete -c desk-gate -n '__fish_seen_subcommand_from config' -l json -d 'Print the settings as JSON'
complete -c desk-gate -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'
complete -c desk-gate -n '__fish_seen_subcommand_from help' -a 'status allow block auto config check daemon agent load close probe completions version'
