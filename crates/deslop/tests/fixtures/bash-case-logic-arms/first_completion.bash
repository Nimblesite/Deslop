complete_accept() {
    case "$1" in
        -a|--accept)
            local keys
            keys=$(list_keys --unaccepted)
            COMPREPLY=( $(compgen -W "$keys" -- "$cur") )
            return 0
            ;;
    esac
}
