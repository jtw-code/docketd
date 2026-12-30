use crate::{lexer::Token, Diagnostic};
use docketed_core::model::Identity;

#[derive(Clone, Copy, Default)]
pub(super) struct Directory<'a> {
    pub owner_id: Option<&'a str>,
    pub people: &'a [Identity],
}

impl<'a> Directory<'a> {
    pub fn current(self, token: &Token) -> Result<&'a Identity, Diagnostic> {
        self.people
            .iter()
            .find(|p| Some(p.id.as_str()) == self.owner_id && p.owner_id.is_none() && p.active)
            .ok_or_else(|| token.error("This function requires an active human owner"))
    }

    pub fn lookup(self, token: &Token) -> Result<&'a Identity, Diagnostic> {
        if self.owner_id.is_none() {
            return Err(token.error("Identity lookup requires a user directory"));
        }
        // A rename must never change which principal a stable ID selects.
        if let Some(person) = self.people.iter().find(|p| p.id == token.text) {
            return Ok(person);
        }
        let mut matches = self
            .people
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(&token.text));
        let person = matches
            .next()
            .ok_or_else(|| token.error("Unknown identity. Use an ID or display name"))?;
        if matches.next().is_some() {
            return Err(token.error("Ambiguous display name. Use a stable identity ID"));
        }
        Ok(person)
    }

    pub fn agents(self, owner: &'a Identity) -> impl Iterator<Item = &'a str> {
        self.people
            .iter()
            .filter(move |p| owner.active && p.active && p.owner_id.as_ref() == Some(&owner.id))
            .map(|p| p.id.as_str())
    }
}
