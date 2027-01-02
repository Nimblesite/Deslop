second_dispatch() {
    case "$1" in
        migrate) target="_bash-it-migrate" ;;
        version) target="_bash-it-version" ;;
        restart) target="_bash-it-restart" ;;
        reload) target="_bash-it-reload" ;;
        *) return 1 ;;
    esac
    echo "$target"
}
