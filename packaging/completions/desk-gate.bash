# bash completion for desk-gate. Installed as
# share/bash-completion/completions/desk-gate, or: desk-gate completions bash
_desk_gate() {
    local cur prev
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD - 1]}"
    local commands="status allow block auto config daemon agent load close probe migrate-config completions help version"

    local lists="sources users ports"
    local numbers="idle_minutes drain_seconds min_mem_available_mib gpu_reset_cooldown_minutes"

    if [ "$COMP_CWORD" -eq 1 ]; then
        mapfile -t COMPREPLY < <(compgen -W "$commands --help --version" -- "$cur")
        return
    fi
    case "${COMP_WORDS[1]}" in
        status)
            mapfile -t COMPREPLY < <(compgen -W "--json --help" -- "$cur")
            ;;
        allow | block)
            mapfile -t COMPREPLY < <(compgen -W "30min 1hour 2hours 4hours 8hours --help" -- "$cur")
            ;;
        migrate-config)
            case "$prev" in
                --from | --to)
                    mapfile -t COMPREPLY < <(compgen -f -- "$cur")
                    ;;
                *)
                    mapfile -t COMPREPLY < <(compgen -W "--from --to --force --help" -- "$cur")
                    ;;
            esac
            ;;
        config)
            case "$COMP_CWORD:$prev" in
                2:*) mapfile -t COMPREPLY < <(compgen -W "get add remove set --json --help" -- "$cur") ;;
                3:add | 3:remove) mapfile -t COMPREPLY < <(compgen -W "$lists" -- "$cur") ;;
                3:set) mapfile -t COMPREPLY < <(compgen -W "$numbers" -- "$cur") ;;
                3:get) mapfile -t COMPREPLY < <(compgen -W "$lists $numbers --json" -- "$cur") ;;
            esac
            ;;
        completions)
            mapfile -t COMPREPLY < <(compgen -W "bash zsh fish" -- "$cur")
            ;;
        help)
            mapfile -t COMPREPLY < <(compgen -W "$commands" -- "$cur")
            ;;
        *)
            mapfile -t COMPREPLY < <(compgen -W "--help" -- "$cur")
            ;;
    esac
}
complete -F _desk_gate desk-gate
