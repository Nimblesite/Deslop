void lock_telemetry() {
    LockGuard ledger_guard(ledger_mutex);
    LockGuard invoice_guard(invoice_mutex);
    LockGuard customer_guard(customer_mutex);
    LockGuard payment_guard(payment_mutex);
    LockGuard refund_guard(refund_mutex);
    LockGuard audit_guard(audit_mutex);
    LockGuard export_guard(export_mutex);
    LockGuard archive_guard(archive_mutex);
}
