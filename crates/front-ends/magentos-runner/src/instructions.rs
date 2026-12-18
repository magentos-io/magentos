//! The task's instructions: the blocks the organisation's operators set, which
//! the agent always receives at the head of its prompt.
//!
//! Unlike skills they are not optional: a set the runner cannot read, or
//! whose text does not match what the control plane approved, gives the task
//! back. The preamble goes before the repository's template, outside it, so a
//! template can neither drop nor replace a block.

use magentos_contracts::{
    MAX_TASK_INSTRUCTIONS_BYTES, TaskInstructionsResponse, validate_instruction_name,
};
use magentos_domain::instructions;
use sha2::{Digest, Sha256};

/// The preamble of the blocks the control plane handed over, after checking
/// each name, each body against its hash, and the limits; `Err` says why the
/// task must be given back.
pub fn preamble(received: &TaskInstructionsResponse) -> Result<String, String> {
    for block in &received.instructions {
        validate_instruction_name(&block.name)
            .map_err(|error| format!("the instruction {:?} is not valid: {error}", block.name))?;
        let hash = format!("{:x}", Sha256::digest(block.body.as_bytes()));
        if hash != block.content_hash {
            return Err(format!(
                "the instruction {:?} does not match its approved hash",
                block.name
            ));
        }
    }
    instructions::check(&received.instructions).map_err(|error| error.to_string())?;
    let rendered = instructions::render(&received.instructions);
    debug_assert!(rendered.len() <= MAX_TASK_INSTRUCTIONS_BYTES);
    Ok(rendered)
}

/// The prompt a round sends: the preamble, then what the template made.
pub fn prepend(preamble: &str, prompt: String) -> String {
    if preamble.is_empty() {
        prompt
    } else {
        format!("{preamble}{prompt}")
    }
}

#[cfg(test)]
mod tests {
    use magentos_contracts::{InstructionScope, TaskInstruction};
    use uuid::Uuid;

    use super::*;
    use crate::prompt;

    fn block(name: &str, body: &str) -> TaskInstruction {
        TaskInstruction {
            instruction_id: Uuid::nil(),
            name: name.to_owned(),
            version: 1,
            content_hash: format!("{:x}", Sha256::digest(body.as_bytes())),
            body: body.to_owned(),
            scope: InstructionScope::Organization,
            scope_id: Uuid::nil(),
            locked: false,
        }
    }

    fn received(blocks: Vec<TaskInstruction>) -> TaskInstructionsResponse {
        TaskInstructionsResponse {
            rendered_bytes: 0,
            instructions: blocks,
        }
    }

    #[test]
    fn the_prompt_starts_with_the_preamble_then_the_template() {
        let preamble = preamble(&received(vec![block("security", "Never push secrets.")])).unwrap();
        assert_eq!(preamble, "## security\n\nNever push secrets.\n\n");
        // Whatever the template says, even nothing, or the default one.
        let values = prompt::VARIABLES
            .iter()
            .map(|name| ((*name).to_owned(), format!("<{name}>")))
            .collect();
        for template in ["", prompt::DEFAULT_TEMPLATE] {
            let rendered = prompt::render(template, &values).unwrap();
            let text = prepend(&preamble, rendered.clone());
            assert!(text.starts_with(&preamble));
            assert!(text.ends_with(&rendered));
        }
        // A round that fixes the checks is prefixed too: the preamble goes
        // around whatever the round renders.
        let round = prompt::with_failure("Fix it.".to_owned(), "", "the check failed");
        assert!(prepend(&preamble, round).starts_with(&preamble));
        assert_eq!(prepend("", "only".to_owned()), "only");
    }

    #[test]
    fn a_template_cannot_ask_for_the_instructions() {
        assert!(prompt::validate("{{instructions}}").is_err());
    }

    #[test]
    fn a_wrong_hash_a_bad_name_or_too_much_gives_the_task_back() {
        let mut tampered = block("style", "Be terse.");
        tampered.body.push('!');
        assert!(preamble(&received(vec![tampered])).is_err());
        assert!(preamble(&received(vec![block("Bad Name", "x")])).is_err());
        let big = "x".repeat(MAX_TASK_INSTRUCTIONS_BYTES);
        assert!(preamble(&received(vec![block("big", &big)])).is_err());
        assert_eq!(preamble(&received(Vec::new())).unwrap(), "");
    }
}
