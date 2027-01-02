resolve_knife() {
    local arg="$1"
    case "$arg" in
        *NODE*) REGEN_CMD="knife node list" ;;
        *ENVIRONMENT*) REGEN_CMD="knife environment list" ;;
        *ROLE*) REGEN_CMD="knife role list" ;;
        *USER*) REGEN_CMD="knife user list" ;;
        *) continue ;;
    esac
    _kac_regen_cache "$REGEN_CMD"
    COMPREPLY=( $(compgen -W "$LIST" -- "$cur") )
}
