resolve_helper() {
    case "$1" in
        migrate)
            func="_bash-it-migrate"
            ;;
        version)
            func="_bash-it-version"
            ;;
        restart)
            func="_bash-it-restart"
            ;;
        reload)
            func="_bash-it-reload"
            ;;
        *)
            reference "bash-it"
            return
            ;;
    esac
    if ! _is_function "$func"; then
        return 1
    fi
}
