//! Turn an existing traced IRC into a movie without opening a window.
use super::{args::TsMovie as Command, io, movie_input::MovieInput};
use crate::path_orbitals::{MovieSettings as Settings, movie::Movie};
use std::{fs, io::Write, path::Path};

#[cfg(target_os = "linux")]
use reshiki_linux::mp4;
#[cfg(target_os = "macos")]
use reshiki_macos::mp4;
#[cfg(windows)]
use reshiki_windows::mp4;

fn require_new(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("{} already exists", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot inspect {}: {e}", path.display())),
    }
}

pub(super) fn run(command: Command, err: &mut dyn Write) -> Result<(), String> {
    let Command {
        from,
        result,
        output,
        posters,
        settings,
    } = command;
    require_new(&output)?;
    let names = ["R.png", "TS.png", "P.png"];
    if let Some(dir) = &posters {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        for name in names {
            require_new(&dir.join(name))?;
        }
    }
    // Check the destination before starting the orbital worker. Platform
    // encoders require a new file on the same volume as the final movie.
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = tempfile::tempdir_in(parent)
        .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    let mut input = MovieInput::read(&from, result, !settings.tracks.is_empty())?;
    for warning in &input.warnings {
        let _ = writeln!(err, "reshiki: warning: {warning}");
    }
    input.forming.extend(input.breaking);
    let movie = Movie::new(
        &input.path,
        input.reactant_hartree,
        &input.forming,
        &settings,
    )?;
    let _ = writeln!(
        err,
        "Encoding {} frames at {} fps{}",
        movie.sequence.len(),
        settings.fps,
        if settings.tracks.is_empty() {
            String::new()
        } else {
            format!(" · {}", movie.labels.join(" | "))
        }
    );
    let temporary = staging.path().join("path.mp4");
    encode(&temporary, &settings, &movie)?;
    // Roll back only the stills we created if a later output fails.
    let mut stills = Vec::new();
    if let Some(dir) = posters {
        for (name, index) in names
            .into_iter()
            .zip([0, movie.ts, movie.energies.len() - 1])
        {
            let png = movie
                .raster(index)?
                .encode_png()
                .map_err(|e| e.to_string())?;
            let path = dir.join(name);
            io::write_output(&path, &png, false)?;
            stills.push(tempfile::TempPath::try_from_path(path).map_err(|e| e.to_string())?);
        }
    }
    let file = tempfile::TempPath::try_from_path(&temporary).map_err(|e| e.to_string())?;
    file.persist_noclobber(&output)
        .map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    for mut still in stills {
        still.disable_cleanup(true);
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn encode(path: &Path, settings: &Settings, movie: &Movie) -> Result<(), String> {
    let [width, height] = settings.size;
    let video = mp4::VideoSettings {
        width,
        height,
        fps: settings.fps,
        per_frame: false,
        background: [255; 3],
    };
    let complete = mp4::encode(
        path,
        video,
        &movie.sequence,
        || false,
        |_| {},
        |_, i| Ok(movie.raster(i)?.take()),
    )
    .map_err(|error| error.to_string())?;
    if !complete {
        return Err("Movie encoding was canceled".into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn encode(_: &Path, _: &Settings, _: &Movie) -> Result<(), String> {
    Err("MP4 encoding requires macOS, Linux or Windows".into())
}

#[cfg(test)]
mod tests;
