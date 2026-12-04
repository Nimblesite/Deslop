//! The Rust sources seeded into the three-relation corpus: one pair per
//! clone relation, shaped so their mass and kind orders disagree.

/// A long systematically-renamed pair ([CLONE-BUCKETS-ROUTING] folds it
/// to `nearly_identical`). `for`-shaped so it can never merge with the
/// `while let`-shaped similar pair below.
pub(super) const NEARLY_SIDE_LEDGER: &str = r"pub fn settle_ledger(entries: &[Entry], ceiling: i64) -> Ledger {
    let mut ledger = Ledger::new();
    let mut carried = 0;
    let mut skipped = 0;
    for entry in entries {
        let amount = entry.amount();
        if amount > ceiling {
            skipped += 1;
            continue;
        }
        carried += amount;
        ledger.record(entry.id(), amount);
        if carried > ceiling {
            ledger.mark_overflow(entry.id());
            carried = ceiling;
        }
        ledger.touch(entry.id());
    }
    ledger.set_carried(carried);
    ledger.set_skipped(skipped);
    ledger
}
";

/// The ledger under a one-for-one rename of every identifier — the
/// other side of the `nearly_identical` relation.
pub(super) const NEARLY_SIDE_JOURNAL: &str = r"pub fn reconcile_journal(records: &[Record], cap: i64) -> Journal {
    let mut journal = Journal::new();
    let mut accrued = 0;
    let mut dropped = 0;
    for record in records {
        let value = record.value();
        if value > cap {
            dropped += 1;
            continue;
        }
        accrued += value;
        journal.record(record.id(), value);
        if accrued > cap {
            journal.mark_overflow(record.id());
            accrued = cap;
        }
        journal.touch(record.id());
    }
    journal.set_accrued(accrued);
    journal.set_dropped(dropped);
    journal
}
";

/// One side of a copied `while let` drain loop whose second side
/// changes several operations (fresh report, an added `else` arm, a
/// `finish()` exit) on top of the rename — edits past the
/// nearly-identical band, so the pair folds to `loosely_similar`.
pub(super) const SIMILAR_SIDE_DRAIN: &str = r"pub fn drain_queue(queue: &mut Vec<Task>, budget: i64) -> Summary {
    let mut summary = Summary::new();
    let mut spent = 0;
    while let Some(task) = queue.pop() {
        let cost = task.cost();
        if spent + cost > budget {
            summary.deferred += 1;
            continue;
        }
        spent += cost;
        summary.completed += 1;
        if task.is_large() {
            summary.large += 1;
        }
        summary.earned += task.reward();
    }
    summary.spent = spent;
    summary
}
";

/// The drain loop under a rename plus real operation edits — the
/// `loosely_similar` side of the fixture.
pub(super) const SIMILAR_SIDE_INBOX: &str = r"pub fn empty_inbox(inbox: &mut Vec<Mail>, allowance: i64) -> Report {
    let mut report = Report::fresh(allowance);
    let mut used = 0;
    while let Some(mail) = inbox.pop() {
        let weight = mail.weight();
        if used + weight > allowance {
            report.postponed += 1;
            continue;
        }
        used += weight;
        report.handled += 1;
        if mail.is_heavy() {
            report.heavy += 1;
        } else {
            report.skipped += 1;
        }
        report.scored += mail.points();
    }
    report.used = used;
    report.finish()
}
";

/// A short byte-identical pair — the `identical` relation, deliberately
/// lighter than both other pairs so the fixture's mass order and kind
/// order disagree.
pub(super) const IDENTICAL_CHECKSUM: &str = r"pub fn checksum(values: &[i64]) -> i64 {
    let mut hash = 7;
    for value in values {
        hash = hash * 31 + value;
        if hash > 1000000 { hash = hash % 1000003; }
    }
    hash
}
";
