# Job Scheduling (Cron)

Schedule recurring jobs with agent context (tier, scope, credentials) and overlap protection:

```bash
yu cron add health-check \
  --schedule "*/5 * * * *" \
  --command "yu service health my-api" \
  --overlap skip

yu cron add nightly-backup \
  --schedule "0 2 * * *" \
  --command "yu app exec run 'python backup.py'" \
  --tier 1 --scope /home/operator/data \
  --credentials DB_URL \
  --timeout 3600

yu cron list
yu cron status health-check
yu cron logs health-check --limit 10
yu cron enable health-check
yu cron disable health-check
yu cron remove health-check
yu cron run health-check         # manual trigger
```

A job with `--credentials` uses a saved password or key while nobody is present, so
the owner approves each one when the job is created. The command waits up to two
minutes for that decision; other jobs need no approval.

Overlap policies: `skip` (default — skip if previous still running), `queue`, `kill`, `allow`.

An external scheduler calls `yu cron tick` every minute to process due jobs.
