//! Instructions: which blocks a task's agent receives, in which order, and
//! the preamble they make. Pure, no I/O.
//!
//! The server counts the preamble's size and the runner renders it with the
//! same [`render`], so the size checked is the size delivered.

use magentos_contracts::{
    InstructionOrigin, InstructionRef, InstructionScope, MAX_TASK_INSTRUCTIONS,
    MAX_TASK_INSTRUCTIONS_BYTES, ScopeInstruction, TaskInstruction,
};
use thiserror::Error;
use uuid::Uuid;

use crate::inventory::{Assigned, Resolved, resolve_by_name};

/// A set of blocks over the limits a task receives: never cut, since a block
/// "always delivered" must not disappear in silence.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error(
    "the instructions come to {blocks} blocks and {bytes} bytes; a task receives at most \
     {MAX_TASK_INSTRUCTIONS} blocks and {MAX_TASK_INSTRUCTIONS_BYTES} bytes"
)]
pub struct TooLarge {
    /// How many blocks.
    pub blocks: usize,
    /// How many bytes, rendered.
    pub bytes: usize,
}

/// The instructions a task receives, in the order of delivery: one per name,
/// a locked organisation block winning, otherwise the most specific.
pub fn resolve(candidates: Vec<TaskInstruction>) -> Result<Vec<TaskInstruction>, TooLarge> {
    let winners = winners(candidates);
    check(&winners)?;
    Ok(winners)
}

/// Whether a set of blocks fits what a task receives.
pub fn check(instructions: &[TaskInstruction]) -> Result<(), TooLarge> {
    let bytes = render(instructions).len();
    if instructions.len() > MAX_TASK_INSTRUCTIONS || bytes > MAX_TASK_INSTRUCTIONS_BYTES {
        return Err(TooLarge {
            blocks: instructions.len(),
            bytes,
        });
    }
    Ok(())
}

/// The winners in the order of delivery, without the limits: the
/// organisation's by name, then the others by name.
pub fn winners(candidates: Vec<TaskInstruction>) -> Vec<TaskInstruction> {
    ordered(resolved(candidates))
        .into_iter()
        .map(|resolved| resolved.winner.item)
        .collect()
}

/// The preamble: for each block, `## <name>`, a blank line, its body without
/// trailing blanks, and a blank line.
pub fn render(instructions: &[TaskInstruction]) -> String {
    let mut preamble = String::new();
    for instruction in instructions {
        preamble.push_str("## ");
        preamble.push_str(&instruction.name);
        preamble.push_str("\n\n");
        preamble.push_str(instruction.body.trim_end());
        preamble.push_str("\n\n");
    }
    preamble
}

/// What the page of a node shows: each block its tasks receive, in the order
/// of delivery, where it comes from, what it replaces, and whether it is
/// locked. `candidates` are the blocks assigned to the node and the nodes
/// above it.
pub fn effective(
    candidates: Vec<TaskInstruction>,
    here: (InstructionScope, Uuid),
) -> Vec<ScopeInstruction> {
    ordered(resolved(candidates))
        .into_iter()
        .map(|Resolved { winner, shadowed }| {
            let block = winner.item;
            ScopeInstruction {
                origin: if (block.scope, block.scope_id) == here {
                    InstructionOrigin::DefinedHere
                } else {
                    InstructionOrigin::Inherited
                },
                // The block it replaces is the most specific of those it beat
                // that sit above it.
                replaces: shadowed
                    .into_iter()
                    .find(|lost| lost.scope < block.scope)
                    .map(|lost| InstructionRef {
                        instruction_id: lost.item.instruction_id,
                        version: lost.item.version,
                        scope: lost.item.scope,
                        scope_id: lost.item.scope_id,
                    }),
                instruction_id: block.instruction_id,
                name: block.name,
                version: block.version,
                content_hash: block.content_hash,
                scope: block.scope,
                scope_id: block.scope_id,
                locked: block.locked,
            }
        })
        .collect()
}

type Block = Resolved<TaskInstruction, InstructionScope>;

fn resolved(candidates: Vec<TaskInstruction>) -> Vec<Block> {
    resolve_by_name(candidates.into_iter().map(|instruction| Assigned {
        name: instruction.name.clone(),
        scope: instruction.scope,
        locked: instruction.locked,
        item: instruction,
    }))
    .into_values()
    .collect()
}

/// The organisation's winners first, then the others; by name within each
/// (the input is by name already).
fn ordered(blocks: Vec<Block>) -> Vec<Block> {
    let (mut first, rest): (Vec<_>, Vec<_>) = blocks
        .into_iter()
        .partition(|block| block.winner.scope == InstructionScope::Organization);
    first.extend(rest);
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use InstructionScope::{Agent, Organization, Project, Repository};

    fn node(scope: InstructionScope) -> Uuid {
        Uuid::from_u128(scope as u128 + 1)
    }

    fn block(name: &str, scope: InstructionScope, body: &str) -> TaskInstruction {
        TaskInstruction {
            instruction_id: Uuid::new_v4(),
            name: name.to_owned(),
            version: 1,
            content_hash: String::new(),
            body: body.to_owned(),
            scope,
            scope_id: node(scope),
            locked: false,
        }
    }

    fn names(instructions: &[TaskInstruction]) -> Vec<(&str, InstructionScope)> {
        instructions
            .iter()
            .map(|instruction| (instruction.name.as_str(), instruction.scope))
            .collect()
    }

    #[test]
    fn blocks_of_different_names_add_up() {
        let resolved = resolve(vec![
            block("tests", Project, "T"),
            block("style", Organization, "S"),
        ])
        .unwrap();
        assert_eq!(
            names(&resolved),
            [("style", Organization), ("tests", Project)]
        );
    }

    #[test]
    fn the_most_specific_wins_a_name_whatever_the_order() {
        let all = [
            block("style", Organization, "o"),
            block("style", Project, "p"),
            block("style", Repository, "r"),
            block("style", Agent, "a"),
        ];
        for count in (1..=all.len()).rev() {
            let present = &all[..count];
            let expected = present[count - 1].scope;
            for rotation in 0..count {
                let mut rotated = present.to_vec();
                rotated.rotate_left(rotation);
                assert_eq!(names(&resolve(rotated).unwrap()), [("style", expected)]);
            }
        }
    }

    #[test]
    fn a_locked_organization_block_wins_over_any_lower_one() {
        let mut locked = block("security", Organization, "org");
        locked.locked = true;
        let lower = block("security", Agent, "agent");
        for candidates in [
            vec![locked.clone(), lower.clone()],
            vec![lower.clone(), locked.clone()],
        ] {
            let resolved = resolve(candidates).unwrap();
            assert_eq!(resolved.len(), 1);
            assert_eq!(resolved[0].body, "org");
        }
        let shadowed = resolve_by_name([locked, lower].map(|instruction| Assigned {
            name: instruction.name.clone(),
            scope: instruction.scope,
            locked: instruction.locked,
            item: instruction,
        }));
        assert_eq!(shadowed["security"].shadowed[0].scope, Agent);
    }

    #[test]
    fn an_unlocked_organization_block_is_overridden() {
        let resolved = resolve(vec![
            block("security", Organization, "org"),
            block("security", Agent, "agent"),
        ])
        .unwrap();
        assert_eq!(names(&resolved), [("security", Agent)]);
    }

    #[test]
    fn delivery_order_is_organization_first_then_by_name() {
        let resolved = resolve(vec![
            block("beta", Project, "b"),
            block("alpha", Agent, "a"),
            block("zeta", Organization, "z"),
        ])
        .unwrap();
        assert_eq!(
            names(&resolved),
            [("zeta", Organization), ("alpha", Agent), ("beta", Project)]
        );
    }

    #[test]
    fn render_puts_each_block_under_its_heading() {
        let rendered = render(&[block("a", Project, "A\n\n  \n"), block("b", Agent, "B")]);
        assert_eq!(rendered, "## a\n\nA\n\n## b\n\nB\n\n");
        assert_eq!(render(&[]), "");
    }

    #[test]
    fn too_many_or_too_large_is_an_error_not_a_cut() {
        let many: Vec<_> = (0..=MAX_TASK_INSTRUCTIONS)
            .map(|n| block(&format!("b{n:03}"), Project, "x"))
            .collect();
        let error = resolve(many.clone()).unwrap_err();
        assert_eq!(error.blocks, MAX_TASK_INSTRUCTIONS + 1);
        assert!(resolve(many[..MAX_TASK_INSTRUCTIONS].to_vec()).is_ok());

        // The size counted is the rendered one, headings included.
        let heading = "## big\n\n\n\n".len();
        let fits = block(
            "big",
            Project,
            &"x".repeat(MAX_TASK_INSTRUCTIONS_BYTES - heading),
        );
        assert_eq!(
            render(std::slice::from_ref(&fits)).len(),
            MAX_TASK_INSTRUCTIONS_BYTES
        );
        assert!(resolve(vec![fits]).is_ok());
        let over = block(
            "big",
            Project,
            &"x".repeat(MAX_TASK_INSTRUCTIONS_BYTES - heading + 1),
        );
        let error = resolve(vec![over]).unwrap_err();
        assert_eq!(error.bytes, MAX_TASK_INSTRUCTIONS_BYTES + 1);
    }

    #[test]
    fn effective_reports_origin_replacement_and_lock() {
        let mut security = block("security", Organization, "s");
        security.locked = true;
        let style_org = block("style", Organization, "o");
        let tests_project = block("tests", Project, "p");
        let tests_here = block("tests", Repository, "r");
        let lint_here = block("lint", Repository, "l");
        let entries = effective(
            vec![
                tests_here.clone(),
                security.clone(),
                style_org.clone(),
                tests_project.clone(),
                lint_here,
            ],
            (Repository, node(Repository)),
        );
        let seen: Vec<_> = entries
            .iter()
            .map(|entry| {
                (
                    entry.name.as_str(),
                    entry.origin,
                    entry.replaces.map(|replaced| replaced.instruction_id),
                    entry.locked,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("security", InstructionOrigin::Inherited, None, true),
                ("style", InstructionOrigin::Inherited, None, false),
                ("lint", InstructionOrigin::DefinedHere, None, false),
                (
                    "tests",
                    InstructionOrigin::DefinedHere,
                    Some(tests_project.instruction_id),
                    false
                ),
            ]
        );
    }
}
