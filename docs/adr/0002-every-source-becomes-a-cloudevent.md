# Every analytics source becomes a CloudEvent

Analytics has one input format: the control plane's CloudEvents envelope
(`EventEnvelope`, `io.magentos.<aggregate>.<event>.v<n>`). Runner telemetry,
harness usage, and OTLP metrics are turned into such events by their ingest
adapters, which only authenticate and translate. Raw events are kept, and
facts are projections of them, so a new or changed projection is rebuilt
from history instead of migrated.

## Consequences

- Each adapter is small, and validation, upcasting, deduplication, and
  erasure exist once.
- Projections must not depend on delivery order (JetStream redelivers and
  replicas interleave) unless they declare it and are consumed per
  aggregate.
