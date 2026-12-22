#[cfg(target_arch = "wasm32")]
use super::browser::resolve_generated;
#[cfg(not(target_arch = "wasm32"))]
use super::{Cancel, client, client::CancelOnDrop, local::resolve_generated};
use super::{Error, Identity, IsotopeStyle, NameStatus, Provenance, Record, openclatura, worker};
use crate::molecule_names::GROUP_SCOPE;

#[cfg(not(target_arch = "wasm32"))]
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[cfg(not(target_arch = "wasm32"))]
fn generate_worker(
    smiles: &str,
    style: IsotopeStyle,
    cancel: &Cancel,
) -> Result<openclatura::Name, Error> {
    if cancel.stopped() {
        return Err(Error::Cancelled(
            "Local name generation was canceled".into(),
        ));
    }
    let request = generate_request_with_style(smiles, style)?;
    let bytes = client::run_worker(
        "reshiki-name-generate-",
        &request,
        cancel,
        worker::executable,
    )?;
    parse_response(&bytes, smiles)
}
/// The worker request that names the canonical `smiles` with the openclatura port.
#[cfg(test)]
pub(super) fn generate_request(smiles: &str) -> Result<Vec<u8>, Error> {
    generate_request_with_style(smiles, IsotopeStyle::Iupac)
}

pub(super) fn generate_request_with_style(
    smiles: &str,
    isotope_style: IsotopeStyle,
) -> Result<Vec<u8>, Error> {
    let request = serde_json::to_vec(&worker::Request::Generate {
        protocol: worker::PROTOCOL,
        profile: openclatura::PROFILE.into(),
        smiles: smiles.into(),
        isotope_style,
    })
    .map_err(|e| Error::Worker(e.to_string()))?;
    if request.len() > worker::WIRE_LIMIT {
        return Err(Error::Worker(
            "Local naming request exceeds its wire limit".into(),
        ));
    }
    Ok(request)
}
pub(super) fn parse_response(bytes: &[u8], smiles: &str) -> Result<openclatura::Name, Error> {
    // Keep this wire cap narrower than local::parse_reply's output cap.
    if bytes.len() > worker::WIRE_LIMIT {
        return Err(Error::Worker(
            "Local name generation response exceeds its wire limit".into(),
        ));
    }
    let response: worker::Response = serde_json::from_slice(bytes).map_err(|_| {
        Error::Worker("Local name generation returned an invalid structured result".into())
    })?;
    let worker::Response::Generate(response) = response else {
        return Err(Error::Worker(
            "Local name generation returned a result for a different operation".into(),
        ));
    };
    if response.protocol != worker::PROTOCOL
        || response.profile != openclatura::PROFILE
        || response.input != smiles
    {
        return Err(Error::Worker(
            "Local name generation result has inconsistent profile or input identity".into(),
        ));
    }
    let name = response.result.map_err(Error::Rejected)?;
    worker::check_name(&name.text, "Local name generation returned an invalid name")
        .map_err(Error::Worker)?;
    if let Some(verification) = &name.verification {
        worker::check_name(
            &verification.name,
            "Local name generation returned an invalid neutral parent name",
        )
        .map_err(Error::Worker)?;
        let recovered = openclatura::recover_radical_ion(smiles, &crate::naming::kernel_budget())
            .map_err(Error::Worker)?;
        let Some((neutral, suffix)) = recovered else {
            return Err(Error::Worker(
                "A neutral-parent verification target requires a recoverable radical ion".into(),
            ));
        };
        if super::verify_identity(&neutral, &verification.smiles).is_err()
            || name.text != format!("{} {suffix}", verification.name)
            || name.status != NameStatus::NotPreferred(super::NameReason::RadicalIon)
        {
            return Err(Error::Worker("The radical-ion name or neutral verification target differs from the recovered parent".into()));
        }
    }
    for alternative in &name.alternatives {
        worker::check_name(
            &alternative.name,
            "Local name generation returned an invalid alternative",
        )
        .map_err(Error::Worker)?;
    }
    Ok(name)
}

/// The generator names one connected representative. Import may also
/// carry a counterion alongside the named pair.
pub(super) fn drawing_smiles(
    state: &crate::chemistry::stereo::perception::State,
) -> Result<String, String> {
    let expected = super::import_identity(state)?;
    if !state.metadata.groups.is_empty() && expected.contains('.') {
        return Err("Generating names for stereo groups requires a single molecule".into());
    }
    Ok(expected)
}

pub(super) fn generation_identity(identity: &Identity) -> Result<String, Error> {
    let Some((member, _)) = identity.smiles.split_once(" |") else {
        return super::canonical_smiles(&identity.smiles).map_err(Error::Rejected);
    };
    // Only the canonical group extension supplied by drawing_smiles is an
    // identity. Other CX annotations must not disappear during generation.
    super::canonical_smiles(member).map_err(Error::Rejected)?;
    let input = crate::chemistry::smiles::read(&identity.smiles)
        .map_err(|e| Error::Rejected(e.to_string()))?;
    let expected = drawing_smiles(&input.prepared.state).map_err(Error::Rejected)?;
    if expected != identity.smiles {
        return Err(Error::Rejected(GROUP_SCOPE.into()));
    }
    Ok(expected)
}

pub(super) fn generation_inputs<'a>(
    identity: &'a Identity,
    expected: &'a str,
) -> (&'a str, &'a str) {
    if let Some((member, _)) = expected.split_once(" |") {
        return (member, member);
    }
    (
        identity.generation_smiles(expected),
        identity.naming_smiles.as_deref().unwrap_or(expected),
    )
}

/// A name is returned only after the pinned local decoder exactly reconstructs
/// the native graph. Decoder equivalence is separate from the rule tests.
#[cfg(not(target_arch = "wasm32"))]
pub async fn generate_name(identity: &Identity, cancel: Cancel) -> Result<Record, Error> {
    generate_name_with_options(identity, IsotopeStyle::Iupac, cancel).await
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn generate_name_with_options(
    identity: &Identity,
    style: IsotopeStyle,
    cancel: Cancel,
) -> Result<Record, Error> {
    let expected = generation_identity(identity)?;
    let stop = CancelOnDrop(cancel.clone());
    let (input, ordinary) = generation_inputs(identity, &expected);
    // Ξ/ξ for undefined units is best effort: the generator cannot yet carry
    // them through salts or isotope descriptors, so fall back to the plain name.
    let record = match generate_from(identity, input, &expected, style, &cancel).await {
        Err(error) if input != ordinary && !matches!(error, Error::Cancelled(_)) => {
            generate_from(identity, ordinary, &expected, style, &cancel).await
        }
        result => result,
    };
    drop(stop);
    record
}

#[cfg(not(target_arch = "wasm32"))]
async fn generate_from(
    identity: &Identity,
    input: &str,
    expected: &str,
    style: IsotopeStyle,
    cancel: &Cancel,
) -> Result<Record, Error> {
    let candidate = client::on_slot(
        input,
        cancel,
        &SLOTS,
        "Local name generation is unavailable",
        "Local name generation was canceled",
        "Local naming worker failed",
        move |smiles, cancel| generate_worker(smiles, style, cancel),
    )
    .await;
    finish_generation(identity, expected, candidate, cancel).await
}

pub(super) async fn finish_generation(
    identity: &Identity,
    expected: &str,
    generated: Result<openclatura::Name, Error>,
    cancel: &super::Cancel,
) -> Result<Record, Error> {
    let rejection = match generated {
        Ok(candidate) => {
            return reconstruct(identity, expected.to_owned(), candidate, cancel).await;
        }
        Err(error @ Error::Rejected(_)) => error,
        Err(error) => return Err(error),
    };
    if expected.contains('|') {
        return Err(rejection);
    }
    let Some(alias) = super::catalog::retained_fallback(expected).map_err(Error::Worker)? else {
        return Err(rejection);
    };
    let mut record = reconstruct_name(&alias.name, cancel, false).await?;
    super::verify_identity(expected, &record.smiles)
        .map_err(|error| Error::Rejected(format!("Name reconstruction failed: {error}")))?;
    record.title = alias.name.clone();
    record.systematic_name = Some(alias.name.clone());
    record.name_status = Some(NameStatus::Unverified(super::NameReason::UnauditedPath));
    record.synonyms.retain(|other| other.name != alias.name);
    record.warnings = identity.warnings.clone();
    record.provenance = Provenance::OpsinRustRetainedName {
        source: alias.source.name,
    };
    Ok(record)
}

/// Check every name independently, then apply the Ξ/ξ preference.
/// The browser uses the same selection and reconstruction gate.
pub(super) async fn reconstruct(
    identity: &Identity,
    expected: String,
    mut candidate: openclatura::Name,
    cancel: &super::Cancel,
) -> Result<Record, Error> {
    if let Some((_, group)) = expected.split_once(" |") {
        let prefix = match group.as_bytes().first() {
            Some(b'&') => "rac",
            Some(b'o') => "rel",
            _ => return Err(Error::Rejected(GROUP_SCOPE.into())),
        };
        if candidate.verification.is_some() || candidate.omitted_units != 0 {
            return Err(Error::Rejected(GROUP_SCOPE.into()));
        }
        candidate.text = format!("{prefix}-{}", candidate.text);
        // The preference assessment and alternate names describe only one
        // enantiomer. Verify the complete prefixed name as a normal import.
        candidate.status = NameStatus::Unverified(super::NameReason::UnauditedPath);
        let parsed = reconstruct_name(&candidate.text, cancel, true).await?;
        return generated_record(identity, expected, candidate, &parsed);
    }
    let parser_name = candidate
        .verification
        .as_ref()
        .map_or(&candidate.text, |v| &v.name);
    let primary = reconstruct_name(parser_name, cancel, false).await?;
    let mut alternatives = vec![];
    for alternative in std::mem::take(&mut candidate.alternatives) {
        match reconstruct_name(&alternative.name, cancel, false).await {
            Ok(parsed) => {
                if verify_alternative_identity(&expected, &parsed.smiles, alternative.status)
                    .is_ok()
                {
                    alternatives.push(alternative);
                }
            }
            Err(error @ Error::Cancelled(_)) => return Err(error),
            _ => {}
        }
    }
    // Only a verified Ξ/ξ name can replace the primary name, which has the
    // same identity as `primary`.
    let mut explicit_unknown = false;
    if identity.write_unknown_stereo
        && let Some(alternative) = alternatives
            .iter_mut()
            .find(|alternative| alternative.name.contains(['Ξ', 'ξ']))
    {
        std::mem::swap(&mut candidate.text, &mut alternative.name);
        std::mem::swap(&mut candidate.status, &mut alternative.status);
        candidate.omitted_stereo.clear();
        candidate.omitted_units = 0;
        explicit_unknown = true;
    }
    let mut record = generated_record(identity, expected, candidate, &primary)?;
    if explicit_unknown {
        for warning in &mut record.warnings {
            if let Some(prefix) = warning.strip_suffix("; the name leaves it unspecified") {
                *warning = format!("{prefix}; the name marks it as unknown");
            } else if let Some(prefix) = warning.strip_suffix("; the name leaves them unspecified")
            {
                *warning = format!("{prefix}; the name marks them as unknown");
            }
        }
    }
    record.alternatives = alternatives;
    Ok(record)
}

pub(super) fn verify_alternative_identity(
    expected: &str,
    actual: &str,
    status: NameStatus,
) -> Result<(), String> {
    nazuchem_s2n::verify_alternative_identity(expected, actual, status, &super::kernel_budget())
}

async fn reconstruct_name(
    name: &str,
    cancel: &super::Cancel,
    strict: bool,
) -> Result<Record, Error> {
    if cancel.stopped() {
        return Err(Error::Cancelled(
            "Local name generation was canceled".into(),
        ));
    }
    let parse = |token| async move {
        if strict {
            super::resolve_name(name, token).await
        } else {
            resolve_generated(name, token).await
        }
    };
    // Use a separate token: the resolver's drop guard stops its own operation,
    // while this guard continues to cover cancellation of the whole pipeline.
    #[cfg(not(target_arch = "wasm32"))]
    let decoder = super::Cancel::default();
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::select! {
            result = parse(decoder.clone()) => result,
            () = cancel.cancelled() => {
                decoder.stop();
                Err(Error::Cancelled("Local name generation was canceled".into()))
            },
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        parse(cancel.clone()).await
    }
}

/// The generated name's record, once the parser's `reconstructed` record of
/// it has exactly the `expected` identity.
pub(super) fn generated_record(
    identity: &Identity,
    expected: String,
    candidate: openclatura::Name,
    reconstructed: &Record,
) -> Result<Record, Error> {
    let neutral = candidate.verification.as_ref().map(|v| v.smiles.as_str());
    super::verify_identity(neutral.unwrap_or(&expected), &reconstructed.smiles)
        .map_err(|e| Error::Rejected(format!("Name reconstruction failed: {e}")))?;
    let mut warnings = identity.warnings.clone();
    warnings.push(if neutral.is_some() {
        format!("Generated by {}; its recovered neutral parent was exactly reconstructed by the OPSIN Rust port.", openclatura::PROFILE)
    } else {
        format!("Generated by {} and exactly reconstructed by the OPSIN Rust port.", openclatura::PROFILE)
    });
    // A radical ion's reconstruction is its neutral parent, whose locants do
    // not describe the named structure.
    let locants = if neutral.is_some() {
        None
    } else {
        reconstructed.locants.clone()
    };
    let synonyms = if expected.contains(['.', '|']) {
        vec![]
    } else {
        super::aliases_for_smiles(&expected).map_err(Error::Worker)?
    };
    Ok(Record {
        prepared: None,
        title: candidate.text.clone(),
        systematic_name: Some(candidate.text),
        name_status: Some(candidate.status),
        alternatives: vec![],
        omitted_stereo: candidate.omitted_stereo,
        omitted_units: candidate.omitted_units,
        smiles: expected.clone(),
        canonical_smiles: expected,
        locants,
        synonyms,
        warnings,
        provenance: Provenance::Openclatura,
    })
}

#[cfg(test)]
mod tests;
