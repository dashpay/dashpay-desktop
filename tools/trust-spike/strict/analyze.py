import json, sys, collections
def load(p):
    rows=[]
    for line in open(p):
        line=line.strip()
        if not line: continue
        try: rows.append(json.loads(line))
        except Exception: pass
    return rows
def runs(rows):
    """The probe appends to `--out`, and each process counts `since_start`
    from its own start: one list of rows per `start` record."""
    out=[]
    for r in rows:
        if r["kind"]=="start" or not out: out.append([])
        out[-1].append(r)
    return out
def asked(r):
    """When SPV answered a lookup; rows before `asked_at` have only the
    write time, after the trusted lookup."""
    return r.get("asked_at",r["since_start"])
def summarize(p,rows):
    if not rows: return {"file":p,"empty":True}
    start=next((r for r in rows if r["kind"]=="start"),None)
    synced=next((r["since_start"] for r in rows if r["kind"]=="masternodes_synced"),None)
    first_served=next((asked(r) for r in rows if r["kind"]=="lookup" and r.get("served")),None)
    first_ok=next((r["since_start"] for r in rows if r["kind"]=="read" and r.get("ok")),None)
    end=rows[-1]["since_start"]
    lookups=[r for r in rows if r["kind"]=="lookup"]
    after=[r for r in lookups if synced is not None and asked(r)>=synced]
    first_ask={}
    for r in after:
        k=(r["type"],r["hash"],r["height"])
        if k not in first_ask: first_ask[k]=r
    statuses=collections.Counter(r["spv"] for r in first_ask.values())
    verified=statuses.get("Verified",0)
    mism=sum(1 for r in after if r.get("key_match") is False)
    absent=[r for r in after if r["spv"]=="absent"]
    nonver=[r for r in after if r["spv"]!="Verified"]
    byq=collections.defaultdict(list)
    for r in nonver: byq[r["hash"]].append(r)
    gaps={h:{"n":len(v),"from":round(asked(v[0])),"to":round(asked(v[-1])),"statuses":sorted(set(x["spv"] for x in v)),"heights":sorted(set(x["height"] for x in v))[:3]} for h,v in byq.items()}
    reads=[r for r in rows if r["kind"]=="read"]
    reads_after=[r for r in reads if synced is not None and r["since_start"]>=synced]
    fail=collections.Counter()
    for r in reads_after:
        if not r["ok"]:
            e=(r.get("error") or "none")
            key="strict refusal" if "strict probe" in e else e[:90]
            fail[key]+=1
    distinct_q=len(set(k[1] for k in first_ask))
    return {"file":p.split('/')[-1],"fresh":start.get("fresh") if start else None,"run_s":round(end),
        "mn_synced_s":round(synced,1) if synced is not None else None,
        "first_verified_key_s":round(first_served,1) if first_served is not None else None,
        "first_verified_read_s":round(first_ok,1) if first_ok is not None else None,
        "live_tuples":len(first_ask),"distinct_quorums":distinct_q,"first_ask":dict(statuses),
        "verified_first_ask_pct":round(100*verified/len(first_ask),1) if first_ask else None,
        "lookups_after_sync":len(after),"absent_after_sync":len(absent),"mismatches":mism,
        "reads_after_sync":len(reads_after),"reads_ok_after_sync":sum(1 for r in reads_after if r["ok"]),
        "read_failures_after_sync":dict(fail),"non_verified_quorums_after_sync":gaps}
for p in sys.argv[1:]:
    for i,run in enumerate(runs(load(p))):
        out=summarize(p,run)
        out["run"]=i
        print(json.dumps(out))
