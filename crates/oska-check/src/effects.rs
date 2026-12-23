// SPDX-License-Identifier: Apache-2.0
//! The authority section of the check report, in one place: `oskac check
//! --format=json` and `oskac effects` both print it from here, so the two
//! are the same bytes (spec #1389, ticket #1409).

use crate::context::{resolve, ContextError};
use crate::{json_lines, Attenuation, AuditSite, CheckReport, FnOrTest, FunctionAuthority};

/// The three keys of the authority section, `functions`, `audit` and
/// `attenuations`, each on its own lines at the report's indent, with no
/// trailing newline.
pub(crate) fn section(
    functions: &[&FunctionAuthority],
    audit: &[&AuditSite],
    attenuations: &[&Attenuation],
) -> String {
    let functions: Vec<String> = functions.iter().map(|f| f.to_json()).collect();
    let audit: Vec<String> = audit.iter().map(|a| a.to_json()).collect();
    let attenuations: Vec<String> = attenuations.iter().map(|a| a.to_json()).collect();
    format!(
        "  \"functions\": {},\n  \"audit\": {},\n  \"attenuations\": {}",
        json_lines(&functions),
        json_lines(&audit),
        json_lines(&attenuations)
    )
}

impl CheckReport {
    /// The authority section of [`CheckReport::to_json`] as an object of
    /// its own, for the whole program or, with `function`, for one
    /// function: its entry, its audit sites and its attenuations. The
    /// whole program's lines are byte for byte those of the check report.
    /// `function` is a name of the report, or the tail of one.
    pub fn effects_json(&self, function: Option<&str>) -> Result<String, ContextError> {
        let Some(name) = function else {
            let functions: Vec<_> = self.functions.iter().collect();
            let audit: Vec<_> = self.audit.iter().collect();
            let attenuations: Vec<_> = self.attenuations.iter().collect();
            return Ok(wrap(&section(&functions, &audit, &attenuations)));
        };
        let known: Vec<String> = self.functions.iter().map(|f| f.name.clone()).collect();
        let name = resolve(&known, name)?;
        let functions: Vec<_> = self.functions.iter().filter(|f| f.name == name).collect();
        let audit: Vec<_> = self.audit.iter().filter(|a| a.function == name).collect();
        let attenuations: Vec<_> = self
            .attenuations
            .iter()
            .filter(|a| a.function == FnOrTest::Fn(name.clone()))
            .collect();
        Ok(wrap(&section(&functions, &audit, &attenuations)))
    }
}

fn wrap(section: &str) -> String {
    format!("{{\n{section}\n}}\n")
}
