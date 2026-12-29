# bash completion for desk-gate. Installed as
# share/bash-completion/completions/desk-gate, or: desk-gate completions bash
_desk_gate() {
    local cur
    cur="${COMP_WORDS[COMP_CWORD]}"
    local commands="status allow block auto daemon agent load close probe completions help version"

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
