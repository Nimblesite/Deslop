def normalise(records, limit):
    kept = []
    for record in records:  # every incoming row
        if record.get("name") and record.get("total", 0) > limit:
            # trimmed name, untouched total
            kept.append({"name": record["name"].strip(), "total": record["total"]})
    kept.sort(key=lambda row: row["total"], reverse=True)
    return kept
