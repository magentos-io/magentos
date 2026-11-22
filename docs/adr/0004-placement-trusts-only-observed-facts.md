# Placement trusts only observed facts

Runners are untrusted, so the estimates that decide placement come only from
facts the control plane observed itself: claims, renewals, proposals,
integrations, and lease expiries. Facts a runner reports (phase timings,
token usage, `busy_until`) are kept with `trust = reported` and serve
display and cost; a reported `busy_until` may only bring a slot's estimated
free time earlier when the slot is idle. A runner that lies about its speed
therefore cannot attract work.
