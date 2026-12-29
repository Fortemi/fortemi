-- Existing rows have no sealed input or checkpoint. Never infer either from
-- the legacy counters. New archives clone both constraints and triggers.
CREATE FUNCTION public.guard_embedding_import_checkpoint() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF ROW(NEW.input_sha256, NEW.archive_id, NEW.caller_sha256, NEW.contract_sha256)
       IS DISTINCT FROM ROW(OLD.input_sha256, OLD.archive_id, OLD.caller_sha256, OLD.contract_sha256)
    THEN
        RAISE EXCEPTION 'immutable embedding import identity';
    END IF;
    IF OLD.input_sha256 IS NOT NULL AND (
        OLD.status <> 'applying' OR
        ROW(NEW.id, NEW.tenant_id, NEW.set_id, NEW.run_id, NEW.previous_run_id,
            NEW.manifest, NEW.profiles_count, NEW.deletions_count,
            NEW.initiated_by_user_id, NEW.initiated_by_kind)
        IS DISTINCT FROM
        ROW(OLD.id, OLD.tenant_id, OLD.set_id, OLD.run_id, OLD.previous_run_id,
            OLD.manifest, OLD.profiles_count, OLD.deletions_count,
            OLD.initiated_by_user_id, OLD.initiated_by_kind)
        OR NEW.committed_rows < OLD.committed_rows
        OR NEW.attempt <> OLD.attempt + (NEW.owner_id <> OLD.owner_id)::int
        OR (NEW.owner_id <> OLD.owner_id AND
            (NEW.report <> OLD.report OR NEW.committed_rows <> OLD.committed_rows
             OR NEW.status <> OLD.status))
    ) THEN
        RAISE EXCEPTION 'invalid embedding import transition';
    END IF;
    RETURN NEW;
END $$;

DO $migration$
DECLARE target TEXT;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended('fortemi.archive-ddl',0));
    FOR target IN SELECT table_schema FROM information_schema.tables
        WHERE table_name='embedding_import_run'
        AND (table_schema='public' OR table_schema ~ '^archive_[a-z0-9_]+$')
    LOOP
        EXECUTE format($ddl$
            ALTER TABLE %1$I.embedding_import_run
                ADD COLUMN input_sha256 TEXT,
                ADD COLUMN contract_sha256 TEXT,
                ADD COLUMN caller_sha256 TEXT,
                ADD COLUMN archive_id UUID,
                ADD COLUMN owner_id UUID,
                ADD COLUMN attempt BIGINT,
                ADD COLUMN committed_rows INTEGER,
                ADD CONSTRAINT embedding_import_checkpoint CHECK (
                    num_nonnulls(input_sha256, contract_sha256, caller_sha256,
                                 archive_id, owner_id, attempt, committed_rows) = 0 OR (
                    num_nonnulls(input_sha256, contract_sha256, caller_sha256,
                                 archive_id, owner_id, attempt, committed_rows) = 7
                    AND input_sha256 ~ '^[0-9a-f]{64}$'
                    AND contract_sha256 ~ '^[0-9a-f]{64}$'
                    AND caller_sha256 ~ '^[0-9a-f]{64}$'
                    AND attempt > 0
                    AND committed_rows = inserted_count + updated_count + unchanged_count
                                       + deleted_count + rejected_count
                    AND committed_rows <= profiles_count + deletions_count
                    AND (status <> 'applied' OR committed_rows = profiles_count + deletions_count)
                    AND (status = 'applying') = (finished_at IS NULL)
                ));
            CREATE TRIGGER embedding_import_checkpoint_guard BEFORE UPDATE
                ON %1$I.embedding_import_run FOR EACH ROW
                EXECUTE FUNCTION public.guard_embedding_import_checkpoint();
        $ddl$, target);
    END LOOP;
END $migration$;
