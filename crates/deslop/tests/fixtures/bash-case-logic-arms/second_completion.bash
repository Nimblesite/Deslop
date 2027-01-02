complete_delete() {
    case "$1" in
        -d|--delete)
            local keys
            keys=$(list_keys --accepted)
            COMPREPLY=( $(compgen -W "$keys" -- "$cur") )
            return 0
            ;;
    esac
}
