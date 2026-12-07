//! Matches ready tasks to runner slots by least total cost, tier by tier.
//!
//! Pure: the planner computes each placement's cost with
//! [`crate::placement::evaluate`], and [`solve`] picks the assignment.
//! Tasks of a higher effective priority are matched first, and a lower tier
//! never takes a slot from a higher one. Within a tier the assignment is the
//! exact minimum (the Hungarian method). When the tasks reserve capacity
//! their hosts cannot all give, a repair moves the tasks with the largest
//! share of a host's free capacity to the cheapest slot that still fits, or
//! leaves them waiting. Ties go to the lower index, so the same input always
//! gives the same answer.

use std::collections::BTreeMap;

use magentos_contracts::Quantity;

/// A task to place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    /// Its effective priority: higher tiers are matched first.
    pub priority: i32,
    /// The capacity it reserves while it runs.
    pub demand: BTreeMap<String, Quantity>,
}

/// A slot that can take one task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slot {
    /// Index of its host in [`Problem::hosts`].
    pub host: usize,
}

/// What a host has left. A resource it does not list is not limited here:
/// requirements already kept tasks that need it away.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Host {
    /// Free capacity per resource.
    pub free: BTreeMap<String, Quantity>,
}

/// The tasks, the slots, their hosts, and what each placement costs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Problem {
    /// The tasks.
    pub tasks: Vec<Want>,
    /// The slots.
    pub slots: Vec<Slot>,
    /// The hosts.
    pub hosts: Vec<Host>,
    /// `costs[task][slot]`, in minutes; `None` where the task may not go.
    pub costs: Vec<Vec<Option<f64>>>,
}

/// The slot each task goes to, by task index; `None` to wait.
pub type Assignment = Vec<Option<usize>>;

/// The cost of a matrix cell no assignment may use.
const FORBIDDEN: f64 = 1e12;
/// The cost of leaving a task waiting: above any real placement.
const WAITING: f64 = 1e9;

/// Matches `problem`'s tasks to its slots by least total cost, tier by tier,
/// within the hosts' capacity.
pub fn solve(problem: &Problem) -> Assignment {
    let mut assignment = vec![None; problem.tasks.len()];
    let mut taken = vec![false; problem.slots.len()];
    let mut free: Vec<BTreeMap<String, Quantity>> =
        problem.hosts.iter().map(|host| host.free.clone()).collect();

    let mut order: Vec<usize> = (0..problem.tasks.len()).collect();
    order.sort_by_key(|&task| std::cmp::Reverse(problem.tasks[task].priority));
    for tier in order.chunk_by(|&a, &b| problem.tasks[a].priority == problem.tasks[b].priority) {
        let open: Vec<usize> = (0..problem.slots.len()).filter(|&s| !taken[s]).collect();
        let room = |task: usize, slot: usize, free: &[BTreeMap<String, Quantity>]| {
            fits(&problem.tasks[task].demand, &free[problem.slots[slot].host])
        };
        // Rows: the tier's tasks. Columns: the open slots, then one waiting
        // column per task, so every task has somewhere to go.
        let matrix: Vec<Vec<f64>> = tier
            .iter()
            .map(|&task| {
                open.iter()
                    .map(|&slot| match problem.costs[task][slot] {
                        Some(cost) if room(task, slot, &free) => cost,
                        _ => FORBIDDEN,
                    })
                    .chain(std::iter::repeat_n(WAITING, tier.len()))
                    .collect()
            })
            .collect();
        let mut chosen: Vec<Option<usize>> = hungarian(&matrix)
            .into_iter()
            .map(|column| open.get(column).copied())
            .collect();

        // Repair: a host whose tier tasks together reserve more than it has
        // sheds the task with the largest share of its free capacity.
        let mut displaced = Vec::new();
        for (host, left) in free.iter().enumerate() {
            loop {
                let mut on_host: Vec<usize> = (0..tier.len())
                    .filter(|&row| chosen[row].is_some_and(|s| problem.slots[s].host == host))
                    .collect();
                let total = on_host.iter().fold(BTreeMap::new(), |mut sum, &row| {
                    add(&mut sum, &problem.tasks[tier[row]].demand);
                    sum
                });
                if fits(&total, left) {
                    break;
                }
                on_host.sort_by(|&a, &b| {
                    let share = |row: usize| share(&problem.tasks[tier[row]].demand, left);
                    share(b).total_cmp(&share(a)).then(b.cmp(&a))
                });
                let row = on_host[0];
                chosen[row] = None;
                displaced.push(row);
            }
        }
        for (row, slot) in chosen.iter().enumerate() {
            if let Some(slot) = *slot {
                taken[slot] = true;
                subtract(
                    &mut free[problem.slots[slot].host],
                    &problem.tasks[tier[row]].demand,
                );
            }
        }
        // The displaced tasks, largest first, take the cheapest slot left
        // that fits.
        displaced.sort_by(|&a, &b| {
            let size = |row: usize| {
                problem.tasks[tier[row]]
                    .demand
                    .values()
                    .map(|q| q.0)
                    .sum::<u128>()
            };
            size(b).cmp(&size(a)).then(a.cmp(&b))
        });
        for row in displaced {
            let task = tier[row];
            let best = (0..problem.slots.len())
                .filter(|&slot| !taken[slot] && room(task, slot, &free))
                .filter_map(|slot| problem.costs[task][slot].map(|cost| (slot, cost)))
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            if let Some((slot, _)) = best {
                taken[slot] = true;
                subtract(
                    &mut free[problem.slots[slot].host],
                    &problem.tasks[task].demand,
                );
                chosen[row] = Some(slot);
            }
        }
        for (row, slot) in chosen.into_iter().enumerate() {
            assignment[tier[row]] = slot;
        }
    }
    assignment
}

/// The total cost of `assignment`, without the tasks left waiting.
pub fn total_cost(problem: &Problem, assignment: &Assignment) -> f64 {
    assignment
        .iter()
        .enumerate()
        .filter_map(|(task, slot)| slot.and_then(|slot| problem.costs[task][slot]))
        .sum()
}

fn fits(demand: &BTreeMap<String, Quantity>, free: &BTreeMap<String, Quantity>) -> bool {
    demand
        .iter()
        .all(|(resource, amount)| free.get(resource).is_none_or(|left| amount <= left))
}

fn add(sum: &mut BTreeMap<String, Quantity>, demand: &BTreeMap<String, Quantity>) {
    for (resource, amount) in demand {
        sum.entry(resource.clone()).or_default().0 += amount.0;
    }
}

fn subtract(free: &mut BTreeMap<String, Quantity>, demand: &BTreeMap<String, Quantity>) {
    for (resource, amount) in demand {
        if let Some(left) = free.get_mut(resource) {
            left.0 = left.0.saturating_sub(amount.0);
        }
    }
}

/// The largest share of `free` that `demand` takes, of any resource.
fn share(demand: &BTreeMap<String, Quantity>, free: &BTreeMap<String, Quantity>) -> f64 {
    demand
        .iter()
        .filter_map(|(resource, amount)| {
            free.get(resource).map(|left| {
                #[expect(clippy::cast_precision_loss, reason = "a ratio to order by")]
                let ratio = amount.0 as f64 / left.0.max(1) as f64;
                ratio
            })
        })
        .fold(0.0, f64::max)
}

/// The column of each row in a minimum-cost assignment of a matrix with at
/// least as many columns as rows (the Hungarian method with potentials).
fn hungarian(matrix: &[Vec<f64>]) -> Vec<usize> {
    let rows = matrix.len();
    if rows == 0 {
        return Vec::new();
    }
    let columns = matrix[0].len();
    // 1-based, with row and column 0 as the sentinel.
    let mut u = vec![0.0; rows + 1];
    let mut v = vec![0.0; columns + 1];
    let mut owner = vec![0usize; columns + 1];
    let mut way = vec![0usize; columns + 1];
    for row in 1..=rows {
        owner[0] = row;
        let mut column = 0;
        let mut least = vec![f64::INFINITY; columns + 1];
        let mut used = vec![false; columns + 1];
        loop {
            used[column] = true;
            let current = owner[column];
            let mut delta = f64::INFINITY;
            let mut next = 0;
            for candidate in 1..=columns {
                if used[candidate] {
                    continue;
                }
                let reduced = matrix[current - 1][candidate - 1] - u[current] - v[candidate];
                if reduced < least[candidate] {
                    least[candidate] = reduced;
                    way[candidate] = column;
                }
                if least[candidate] < delta {
                    delta = least[candidate];
                    next = candidate;
                }
            }
            for candidate in 0..=columns {
                if used[candidate] {
                    u[owner[candidate]] += delta;
                    v[candidate] -= delta;
                } else {
                    least[candidate] -= delta;
                }
            }
            column = next;
            if owner[column] == 0 {
                break;
            }
        }
        loop {
            let previous = way[column];
            owner[column] = owner[previous];
            column = previous;
            if column == 0 {
                break;
            }
        }
    }
    let mut result = vec![0; rows];
    for column in 1..=columns {
        if owner[column] != 0 {
            result[owner[column] - 1] = column - 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use rand::{Rng, SeedableRng, rngs::StdRng};

    use super::*;

    fn gib(n: u128) -> Quantity {
        Quantity(n * 1024 * 1024 * 1024 * 1000)
    }

    fn memory(amount: Quantity) -> BTreeMap<String, Quantity> {
        BTreeMap::from([("memory".to_owned(), amount)])
    }

    /// Every assignment of tasks to distinct slots (or to waiting), within
    /// the hosts' capacity: the one placing the most tasks of each tier,
    /// from the highest, then the cheapest.
    fn oracle(problem: &Problem) -> (Vec<usize>, f64) {
        fn walk(
            problem: &Problem,
            task: usize,
            chosen: &mut Assignment,
            best: &mut Option<(Vec<usize>, f64)>,
        ) {
            if task == problem.tasks.len() {
                let mut free: Vec<_> = problem.hosts.iter().map(|h| h.free.clone()).collect();
                for (task, slot) in chosen.iter().enumerate() {
                    if let Some(slot) = slot {
                        let host = &mut free[problem.slots[*slot].host];
                        if !fits(&problem.tasks[task].demand, host) {
                            return;
                        }
                        subtract(host, &problem.tasks[task].demand);
                    }
                }
                let key = placed_by_tier(problem, chosen);
                let cost = total_cost(problem, chosen);
                let better = best
                    .as_ref()
                    .is_none_or(|(k, c)| key > *k || (key == *k && cost < *c - 1e-9));
                if better {
                    *best = Some((key, cost));
                }
                return;
            }
            chosen[task] = None;
            walk(problem, task + 1, chosen, best);
            for slot in 0..problem.slots.len() {
                if problem.costs[task][slot].is_some() && !chosen[..task].contains(&Some(slot)) {
                    chosen[task] = Some(slot);
                    walk(problem, task + 1, chosen, best);
                }
            }
            chosen[task] = None;
        }
        let mut best = None;
        walk(problem, 0, &mut vec![None; problem.tasks.len()], &mut best);
        best.unwrap()
    }

    /// How many tasks are placed in each tier, from the highest.
    fn placed_by_tier(problem: &Problem, assignment: &Assignment) -> Vec<usize> {
        let mut tiers: BTreeMap<std::cmp::Reverse<i32>, usize> = BTreeMap::new();
        for (task, want) in problem.tasks.iter().enumerate() {
            *tiers.entry(std::cmp::Reverse(want.priority)).or_default() +=
                usize::from(assignment[task].is_some());
        }
        tiers.into_values().collect()
    }

    #[test]
    fn the_cheapest_assignment_is_not_the_greedy_one() {
        // Greedy gives task 0 slot 0 (1), leaving task 1 slot 1 (10): 11.
        // The minimum is 2 + 2.
        let problem = Problem {
            tasks: vec![Want::default(), Want::default()],
            slots: vec![Slot { host: 0 }, Slot { host: 1 }],
            hosts: vec![Host::default(), Host::default()],
            costs: vec![vec![Some(1.0), Some(2.0)], vec![Some(2.0), Some(10.0)]],
        };
        assert_eq!(solve(&problem), vec![Some(1), Some(0)]);
    }

    #[test]
    fn a_higher_tier_is_never_displaced() {
        let problem = Problem {
            tasks: vec![
                Want {
                    priority: 1,
                    ..Want::default()
                },
                Want {
                    priority: 9,
                    ..Want::default()
                },
            ],
            slots: vec![Slot { host: 0 }],
            hosts: vec![Host::default()],
            costs: vec![vec![Some(0.0)], vec![Some(50.0)]],
        };
        assert_eq!(solve(&problem), vec![None, Some(0)]);
    }

    #[test]
    fn two_tasks_never_share_capacity_their_host_lacks() {
        // Two 6 GiB tasks, an 8 GiB host with two slots and a 16 GiB one.
        let six = Want {
            priority: 0,
            demand: memory(gib(6)),
        };
        let problem = Problem {
            tasks: vec![six.clone(), six],
            slots: vec![Slot { host: 0 }, Slot { host: 0 }, Slot { host: 1 }],
            hosts: vec![
                Host {
                    free: memory(gib(8)),
                },
                Host {
                    free: memory(gib(16)),
                },
            ],
            costs: vec![vec![Some(0.0), Some(0.0), Some(5.0)]; 2],
        };
        let assignment = solve(&problem);
        assert!(assignment.contains(&Some(2)), "{assignment:?}");
        assert_eq!(assignment.iter().flatten().count(), 2);

        let big = Problem {
            tasks: vec![Want {
                priority: 0,
                demand: memory(gib(8)),
            }],
            slots: vec![Slot { host: 0 }],
            hosts: vec![Host {
                free: memory(gib(4)),
            }],
            costs: vec![vec![Some(0.0)]],
        };
        assert_eq!(solve(&big), vec![None], "an 8 GiB task never goes to 4 GiB");
    }

    #[test]
    fn the_solver_matches_the_brute_force_oracle() {
        let mut rng = StdRng::seed_from_u64(7);
        for _ in 0..300 {
            let tasks = rng.gen_range(1..=5);
            let hosts = rng.gen_range(1..=3);
            let slots = rng.gen_range(1..=5);
            let capacity = rng.gen_bool(0.5);
            let problem = Problem {
                tasks: (0..tasks)
                    .map(|_| Want {
                        // One tier without capacity, so the oracle applies.
                        priority: if capacity { rng.gen_range(0..3) } else { 0 },
                        demand: if capacity {
                            memory(gib(rng.gen_range(1..=6)))
                        } else {
                            BTreeMap::new()
                        },
                    })
                    .collect(),
                slots: (0..slots)
                    .map(|_| Slot {
                        host: rng.gen_range(0..hosts),
                    })
                    .collect(),
                hosts: (0..hosts)
                    .map(|_| Host {
                        free: if capacity {
                            memory(gib(rng.gen_range(2..=10)))
                        } else {
                            BTreeMap::new()
                        },
                    })
                    .collect(),
                costs: (0..tasks)
                    .map(|_| {
                        (0..slots)
                            .map(|_| rng.gen_bool(0.8).then(|| f64::from(rng.gen_range(0..20))))
                            .collect()
                    })
                    .collect(),
            };
            let assignment = solve(&problem);
            // Distinct slots, allowed cells, within capacity.
            let mut free: Vec<_> = problem.hosts.iter().map(|h| h.free.clone()).collect();
            let mut used = std::collections::BTreeSet::new();
            for (task, slot) in assignment.iter().enumerate() {
                if let Some(slot) = *slot {
                    assert!(used.insert(slot), "{problem:?}");
                    assert!(problem.costs[task][slot].is_some(), "{problem:?}");
                    let host = &mut free[problem.slots[slot].host];
                    assert!(fits(&problem.tasks[task].demand, host), "{problem:?}");
                    subtract(host, &problem.tasks[task].demand);
                }
            }
            if !capacity {
                // One tier, no capacity: the assignment is exact.
                let (placed, cost) = oracle(&problem);
                assert_eq!(placed_by_tier(&problem, &assignment), placed, "{problem:?}");
                assert!(
                    (total_cost(&problem, &assignment) - cost).abs() < 1e-6,
                    "{problem:?}: {assignment:?}"
                );
            }
        }
    }
}
