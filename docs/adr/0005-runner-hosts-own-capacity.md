# Runner hosts own capacity

Capacity (memory, CPUs, GPUs) belongs to a runner host, not to an agent.
An agent belongs to one project, but one host runs agents of several
projects at once, so capacity declared per agent would be counted once per
agent. Placement reserves a task's required capacity on the host while the
task runs, across projects, and the Docker executor enforces the same
amounts as container limits.
