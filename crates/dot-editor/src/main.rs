use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "Éditeur de modèles en points de DotEngine

dot-editor [fichier]

Le fichier peut être un modèle (.dotm) ou tout ce que l'éditeur sait importer :
obj, gltf, glb, ply, xyz, vox, png, jpg.";

struct Journal;

impl log::Log for Journal {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Error
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let file = arguments.next();
    if file.as_ref().is_some_and(|word| word == "--help" || word == "-h") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if arguments.next().is_some() {
        eprintln!("{HELP}");
        return ExitCode::FAILURE;
    }
    if log::set_logger(&Journal).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
    match dot_editor::app::run(file.map(PathBuf::from)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
