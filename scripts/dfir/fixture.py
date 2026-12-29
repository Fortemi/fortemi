"""Fixed synthetic #1358 scenario against a private, socket-only PostgreSQL cluster."""

import hashlib
import json
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

MIGRATION = Path(__file__).resolve().parents[2] / "migrations/20260824010300_tenant_audit_events.sql"
MIGRATION_SHA256 = "7ae82de2611ca15ec8e2086988597d7bd18d89361d9af5aa35d6be5e9659921e"
TENANT = "00001358-0000-4000-8000-000000000001"
OTHER = "00001358-0000-4000-8000-000000000002"
ALLOW = "00001358-0000-4000-8000-000000000003"
DENY = "00001358-0000-4000-8000-000000000004"
JOB = "00001358-0000-4000-8000-000000000005"
DEPLOYMENT = "synthetic-hosted-1358"


def require(condition, message):
    if not condition:
        raise ValueError(message)


@contextmanager
def cluster():
    # Never inherit libpq service, password, startup files, database or host settings.
    with tempfile.TemporaryDirectory(prefix="dfir-1358-", dir="/tmp") as tmp:
        env = {"PATH": "/usr/bin:/bin", "HOME": tmp, "LC_ALL": "C", "TZ": "UTC"}

        def execute(*args, sql="", denied=False):
            proc = subprocess.run(args, env=env, cwd=tmp, input=sql, text=True,
                                  capture_output=True, timeout=45)
            if denied:
                require(proc.returncode == 3 and "ERROR:  42501:" in proc.stderr,
                        "expected insufficient privilege")
            else:
                require(proc.returncode == 0, "local PostgreSQL step failed")
            return proc.stdout.strip()

        bindir = Path(execute("pg_config", "--bindir"))
        data = Path(tmp) / "data"
        execute(bindir / "initdb", "-D", data, "-U", "fixture_owner", "--no-sync",
                "--auth-local=trust", "--auth-host=reject", "--encoding=UTF8")
        control = (bindir / "pg_ctl", "-D", data, "-w", "-t", "20")
        execute(*control, "start", "-l", "server.log", "-o", f"-h '' -k {tmp}")

        def query(sql, role="fixture_owner", *, denied=False):
            return execute(bindir / "psql", "-XqAtw", "-v", "ON_ERROR_STOP=1",
                           "-v", "VERBOSITY=verbose", "-h", tmp, "-U", role,
                           "-d", "postgres", sql=sql, denied=denied)

        try:
            require(query("SHOW listen_addresses;") == "", "unexpected TCP listener")
            yield query
        finally:
            execute(*control, "stop", "-m", "fast")


def event(second, action, request, **details):
    return dict(tenant_id=TENANT, deployment=DEPLOYMENT, request_id=request,
                utc=f"2026-12-01T00:00:{second:02d}Z", action=action, **details)


def audit(second, request, outcome):
    return event(second, "auth.decision", request, outcome=outcome,
                 id=f"00001358-0000-4000-8001-{second:012d}", policy="FailClosed")


def complete_job(enqueued):
    return event(4, "worker.completed", enqueued["request_id"], job_id=enqueued["job_id"])


def failure(second, policy):
    # Model hosted Ready dispositions from audit_policy.rs, without a live API.
    action, result = {
        "FailClosed": ("auth.decision", "RejectOperation"),
        "DegradeWithAlert": ("system.dependency", "DegradeWithAlert"),
    }[policy]
    return event(second, action, DENY, policy=policy, result=result, error="database_rejected")


def expected():
    return {
        "requests.json": [
            event(1, "api.accepted", ALLOW),
            event(3, "job.enqueued", ALLOW, job_id=JOB),
            event(4, "worker.completed", ALLOW, job_id=JOB),
            event(8, "api.denied", DENY),
        ],
        "audit.json": [audit(2, ALLOW, "Success"), audit(7, DENY, "Denied")],
        "outage.json": [
            event(5, "auth.decision", DENY, policy="FailClosed",
                  result="RejectOperation", error="database_rejected"),
            event(6, "system.dependency", DENY, policy="DegradeWithAlert",
                  result="DegradeWithAlert", error="database_rejected"),
        ],
    }


def scoped(tenant, sql, mode="READ ONLY"):
    return f"BEGIN {mode}; SET LOCAL app.current_tenant = '{tenant}'; {sql}; COMMIT;"


def insert(row, tenant=TENANT):
    # Only internal constants enter SQL. Simulate PostgresAuditSink::insert_event.
    statement = f"""
        INSERT INTO public.audit_event
          (id,tenant_id,schema_version,idempotency_key,event_ts,observed_ts,
           correlation_id,category,action,outcome,severity,failure_policy,
           visibility,retention,source,attrs)
        VALUES ('{row["id"]}','{tenant}',1,'{row["request_id"]}','{row["utc"]}','{row["utc"]}',
                '{row["request_id"]}','authorization','{row["action"]}','{row["outcome"]}',
                'Info','{row["policy"]}','TenantAudit','Security','Api',
                '{{"deployment":"{DEPLOYMENT}"}}')
        ON CONFLICT DO NOTHING"""
    return scoped(tenant, statement, "READ WRITE")


def prepare(query):
    migration = MIGRATION.read_bytes()
    require(hashlib.sha256(migration).hexdigest() == MIGRATION_SHA256, "audit migration changed")
    query(f"""
        CREATE TABLE public.tenant_registry(id uuid PRIMARY KEY);
        INSERT INTO public.tenant_registry VALUES ('{TENANT}'), ('{OTHER}');
        {migration.decode()}
        CREATE ROLE fixture_writer LOGIN;
        CREATE ROLE fixture_reader LOGIN;
        GRANT SELECT, INSERT ON public.audit_event TO fixture_writer;
        -- Additional exercise-only grant boundary, separate from migration RLS.
        CREATE POLICY case_scope ON public.audit_event AS RESTRICTIVE
          FOR SELECT TO fixture_reader USING (tenant_id = '{TENANT}');
    """)
    require(query("SELECT relrowsecurity AND relforcerowsecurity FROM pg_class "
                  "WHERE oid='public.audit_event'::regclass;") == "t", "RLS disabled")


def generate(query):
    writer = "fixture_writer"
    requests = [event(1, "api.accepted", ALLOW)]
    query(insert(audit(2, ALLOW, "Success")), writer)
    # Same key, different event ID. Only the foreign tenant should get a new row.
    retry = audit(9, ALLOW, "Success")
    query(insert(retry), writer)
    query(insert(retry, OTHER), writer)
    requests.append(event(3, "job.enqueued", ALLOW, job_id=JOB))
    with ThreadPoolExecutor(max_workers=1) as worker:
        requests.append(worker.submit(complete_job, requests[-1]).result())

    query("REVOKE INSERT ON public.audit_event FROM fixture_writer;")
    outage = []
    for second, policy in [(5, "FailClosed"), (6, "DegradeWithAlert")]:
        record = failure(second, policy)
        row = {**audit(second, DENY, "Failure"), **record}
        query(insert(row), writer, denied=True)
        outage.append(record)
    query("GRANT INSERT ON public.audit_event TO fixture_writer;")
    query(insert(audit(7, DENY, "Denied")), writer)
    requests.append(event(8, "api.denied", DENY))
    return requests, outage


COUNT = "SELECT count(*) FROM public.audit_event"
FINGERPRINT = """
    SELECT encode(sha256(convert_to(json_agg(a ORDER BY id)::text, 'UTF8')), 'hex')
    FROM public.audit_event a;
"""
EXPORT = """
    SELECT json_build_object(
        'id',id, 'tenant_id',tenant_id, 'request_id',correlation_id,
        'utc',to_char(event_ts AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"'),
        'action',action, 'outcome',outcome, 'policy',failure_policy,
        'deployment',attrs->>'deployment')
    FROM public.audit_event ORDER BY event_ts, id
"""


def retrieve(query):
    before = query(FINGERPRINT)
    require(len(before) == 64, "missing audit fingerprint")
    require(query(scoped(OTHER, COUNT), "fixture_writer") == "1", "missing control tenant")
    require(query(scoped(TENANT, COUNT), "fixture_writer") == "2", "retry or scope error")
    reader = "fixture_reader"
    query(scoped(TENANT, EXPORT), reader, denied=True)
    query("GRANT SELECT ON public.audit_event TO fixture_reader;")
    try:
        require(query(scoped(OTHER, COUNT), reader) == "0", "foreign scope accepted")
        rows = query(scoped(TENANT, EXPORT), reader)
    finally:
        query("REVOKE SELECT ON public.audit_event FROM fixture_reader;")
    query(scoped(TENANT, EXPORT), reader, denied=True)
    require(query(FINGERPRINT) == before, "audit source changed")
    return [json.loads(line) for line in rows.splitlines()]


@contextmanager
def collect():
    with cluster() as query:
        prepare(query)
        requests, outage = generate(query)
        rows = retrieve(query)
        sources = {"requests.json": requests, "outage.json": outage, "audit.json": rows}
        require(sources == expected(), "unexpected evidence")
        yield sources
