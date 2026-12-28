//! Outil en ligne de commande de DotEngine.

mod arguments;
mod bench;
mod convert;
mod export;
mod info;
mod render;
mod report;
mod rules;

use std::process::ExitCode;

use arguments::{Argument, Arguments, Failure, Result, unknown};
use report::print;

const HELP: &str = "\
Moteur de jeu 2D et 3D tout en points

Utilisation : dotengine <commande> [options]

Commandes :
  info      décrit un modèle
  check     vérifie que des modèles sont valides
  convert   convertit un maillage, un nuage de points, un volume ou une image en modèle
  export    écrit les points d'un modèle dans un fichier PLY
  render    enregistre une image d'un modèle
  rules     liste, vérifie et montre les règles de matière
  bench     mesure les performances de l'affichage sur cette machine

`dotengine help <commande>` détaille les options de chacune.";

type Command = (&'static str, &'static str, fn(&mut Arguments) -> Result<()>);

const COMMANDS: [Command; 7] = [
    ("info", info::HELP, info::describe),
    ("check", info::CHECK_HELP, info::check),
    ("convert", convert::HELP, convert::run),
    ("export", export::HELP, export::run),
    ("render", render::HELP, render::run),
    ("rules", rules::HELP, rules::run),
    ("bench", bench::HELP, bench::run),
];

fn command(name: &str) -> Result<&'static Command> {
    let known = COMMANDS.iter().find(|(known, ..)| *known == name);
    known.ok_or_else(|| Failure::Usage(format!("commande inconnue : {name}")))
}

fn general_help() -> String {
    format!("DotEngine {}\n{HELP}", env!("CARGO_PKG_VERSION"))
}

fn run(mut arguments: Arguments) -> Result<()> {
    let name = match arguments.next()? {
        None => return print(&general_help()),
        Some(Argument::Option(name)) => match name.as_str() {
            "help" | "h" => return print(&general_help()),
            "version" | "V" => return print(&format!("dotengine {}", env!("CARGO_PKG_VERSION"))),
            _ => return Err(unknown(&name)),
        },
        Some(Argument::Value(value)) => value.to_string_lossy().into_owned(),
    };
    if name == "help" {
        return match arguments.next()? {
            Some(Argument::Value(topic)) => print(command(&topic.to_string_lossy())?.1),
            _ => print(&general_help()),
        };
    }
    let (_, help, action) = command(&name)?;
    if arguments.ask_help() { print(help) } else { action(&mut arguments) }
}

fn main() -> ExitCode {
    match run(Arguments::new(std::env::args_os().skip(1))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(message)) => {
            eprintln!("erreur : {message}\n`dotengine help` montre comment utiliser cet outil.");
            ExitCode::from(2)
        }
        Err(Failure::Failed(message)) => {
            eprintln!("erreur : {message}");
            ExitCode::FAILURE
        }
    }
}
