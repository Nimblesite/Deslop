"""Ledger helpers, typed copy."""

from decimal import Decimal


def parse_amount(raw: str) -> Decimal:
    cleaned = raw.strip().replace(",", "")
    if not cleaned:
        raise ValueError("empty amount")
    return Decimal(cleaned).quantize(Decimal("0.01"))


def apply_fee(amount: Decimal, rate: Decimal) -> Decimal:
    fee = (amount * rate).quantize(Decimal("0.01"))
    if fee < Decimal("0.50"):
        fee = Decimal("0.50")
    return amount + fee


def summarise(entries: list[Decimal]) -> dict[str, Decimal]:
    total = sum(entries, Decimal("0"))
    largest = max(entries, default=Decimal("0"))
    average = total / len(entries) if entries else Decimal("0")
    return {"total": total, "largest": largest, "average": average}


def describe(entries: tuple[Decimal, ...], *, separator: str = "\n") -> str:
    summary = summarise(entries)
    lines = [f"{key}: {value}" for key, value in summary.items()]
    return separator.join(lines)
