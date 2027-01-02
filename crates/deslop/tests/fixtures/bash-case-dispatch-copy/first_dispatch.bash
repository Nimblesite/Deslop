first_dispatch() {
    case "$1" in
        migrate) func="_bash-it-migrate" ;;
        version) func="_bash-it-version" ;;
        restart) func="_bash-it-restart" ;;
        reload) func="_bash-it-reload" ;;
        *) return 1 ;;
    esac
    echo "$func"
}
