//! The dependency graph as rows: each task at the depth of its longest chain
//! of prerequisites, so what can start comes first.

use std::collections::HashMap;

use magentos_contracts::{ListDependenciesResponse, TaskId, TaskResponse};

/// One task of the graph.
#[derive(Debug)]
pub struct Node<'a> {
    pub task: &'a TaskResponse,
    /// Length of the longest chain of prerequisites below the task.
    pub depth: usize,
    /// The tasks it waits on, in the graph's order.
    pub waits_on: Vec<&'a TaskResponse>,
    /// How many of those have not completed.
    pub unmet: usize,
    /// How many tasks wait on it.
    pub blocks: usize,
}

impl Node<'_> {
    /// Whether an agent may claim it now, as far as its dependencies go.
    pub fn free(&self) -> bool {
        self.unmet == 0
    }
}

/// Every task of `graph`, shallowest first, then oldest first.
pub fn nodes(graph: &ListDependenciesResponse) -> Vec<Node<'_>> {
    let tasks: HashMap<TaskId, &TaskResponse> =
        graph.tasks.iter().map(|task| (task.id, task)).collect();
    let mut waits_on: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
    let mut blocks: HashMap<TaskId, usize> = HashMap::new();
    for edge in &graph.dependencies {
        waits_on
            .entry(edge.task_id)
            .or_default()
            .push(edge.depends_on_task_id);
        *blocks.entry(edge.depends_on_task_id).or_default() += 1;
    }
    let mut depths: HashMap<TaskId, usize> = HashMap::new();
    let mut nodes: Vec<Node> = graph
        .tasks
        .iter()
        .map(|task| {
            let prerequisites: Vec<&TaskResponse> = waits_on
                .get(&task.id)
                .into_iter()
                .flatten()
                .filter_map(|id| tasks.get(id).copied())
                .collect();
            Node {
                task,
                depth: depth(task.id, &waits_on, &mut depths, 0),
                unmet: prerequisites
                    .iter()
                    .filter(|prerequisite| prerequisite.status != "completed")
                    .count(),
                waits_on: prerequisites,
                blocks: blocks.get(&task.id).copied().unwrap_or(0),
            }
        })
        .collect();
    nodes.sort_by_key(|node| (node.depth, node.task.created_at, node.task.id.0));
    nodes
}

/// The longest chain below `id`. The API keeps the graph acyclic; `guard`
/// still stops a cycle from recursing forever.
fn depth(
    id: TaskId,
    waits_on: &HashMap<TaskId, Vec<TaskId>>,
    depths: &mut HashMap<TaskId, usize>,
    guard: usize,
) -> usize {
    if let Some(depth) = depths.get(&id) {
        return *depth;
    }
    if guard > waits_on.len() {
        return 0;
    }
    let depth = waits_on
        .get(&id)
        .into_iter()
        .flatten()
        .map(|prerequisite| depth(*prerequisite, waits_on, depths, guard + 1) + 1)
        .max()
        .unwrap_or(0);
    depths.insert(id, depth);
    depth
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{ListDependenciesResponse, TaskDependencyResponse};

    use super::nodes;
    use crate::core::fixtures::task;

    #[test]
    fn tasks_sit_at_the_depth_of_their_longest_chain() {
        let [schema, api, ui, docs] = ["schema", "api", "ui", "docs"].map(|title| {
            let mut task = task(title, "ready", None).task;
            if title == "schema" {
                task.status = "completed".to_owned();
            }
            task
        });
        let edge = |task: &magentos_contracts::TaskResponse,
                    on: &magentos_contracts::TaskResponse| {
            TaskDependencyResponse {
                task_id: task.id,
                depends_on_task_id: on.id,
            }
        };
        let graph = ListDependenciesResponse {
            dependencies: vec![edge(&api, &schema), edge(&ui, &api), edge(&ui, &schema)],
            tasks: vec![ui.clone(), docs.clone(), api.clone(), schema.clone()],
        };

        let nodes = nodes(&graph);
        let order: Vec<(&str, usize)> = nodes
            .iter()
            .map(|node| (node.task.title.as_str(), node.depth))
            .collect();

        assert_eq!(order[..2].iter().map(|(_, depth)| *depth).sum::<usize>(), 0);
        assert_eq!(&order[2..], [("api", 1), ("ui", 2)]);
        let api_node = &nodes[2];
        assert!(api_node.free(), "its only prerequisite completed");
        assert_eq!(api_node.blocks, 1);
        let ui_node = &nodes[3];
        assert_eq!((ui_node.waits_on.len(), ui_node.unmet), (2, 1));
    }
}
