# Public workflow maintenance, 26 December 2026

The five most recent direct PR observer runs failed at startup, including
[run 51047930442](https://github.com/edithatogo/fyi-cli/actions/runs/51047930442).
Use completed `CI` runs as read-only wakeups. Keep pushes to `master`, daily
catch-up and manual dispatch. No consuming PR code runs in the observer.

The two callers use [the reviewed standards revision](https://github.com/edithatogo/repository-standards/commit/f94e23c96bc1a5804a15a0c13d718cc304c72c40).
The privacy job retains the repository profile, complete checkout and weekly
schedule. Unsupported files and submodules remain outside the text review.
No local exception, release step or branch setting changes.

Verify the received commit on `master`, a completed CI wakeup and a full
privacy run separately. The original track checkpoints remain closed.
