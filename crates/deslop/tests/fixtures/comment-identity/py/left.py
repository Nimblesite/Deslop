def normalise(records, limit):
    # keep only the populated rows
    kept = []
    for record in records:
        if record.get("name") and record.get("total", 0) > limit:
            kept.append({"name": record["name"].strip(), "total": record["total"]})
    kept.sort(key=lambda row: row["total"], reverse=True)
    return kept
