//! The `frames` command.

use clap::{Parser, Subcommand};
use frames_core::files::Files;
use frames_core::project::{Error, Node, NodeTo, Problem, Project, Severity, absolute};
use frames_core::{paths, relocate, site};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Opens, checks and publishes documentation in DITA, DocBook, MkDocs and Markdown.
#[derive(Parser)]
#[command(name = "frames", version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show a project's tree of topics
    Tree {
        /// The project's folder, or its map, book, mkdocs.yml or frames.toml
        #[arg(default_value = ".")]
        project: PathBuf,
    },
    /// Look for broken links, missing files and XML that isn't well-formed
    Check {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// List each place that uses something Frames doesn't support yet, not only how many there are
        #[arg(long)]
        all: bool,
    },
    /// Publish a project as a website
    Build {
        #[arg(default_value = ".")]
        project: PathBuf,
        /// The folder to put it in: a new one, an empty one, or one made by this command
        #[arg(short, long, default_value = "site")]
        output: PathBuf,
    },
    /// Move or rename a file or folder, and update every link to it
    Mv {
        from: PathBuf,
        to: PathBuf,
        /// The folder whose files are looked through for links
        #[arg(long, default_value = ".")]
        within: PathBuf,
        /// Show what would change, and change nothing
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
}

fn main() -> ExitCode {
    // Everything is printed at the end, so a reader that stops early (`| head`) isn't an error.
    let mut out = String::new();
    let result = run(Args::parse().command, &mut out);
    let _ = std::io::stdout().write_all(out.as_bytes());
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("frames: {e}");
            ExitCode::from(2)
        }
    }
}

/// Does the command. False when it worked, but found errors in the project.
fn run(command: Command, out: &mut String) -> Result<bool, Error> {
    let files = Files::new();
    match command {
        Command::Tree { project } => {
            let project = Project::open(&project, &files)?;
            *out += &format!("{} ({})\n", project.title, project.format);
            tree(&project, &project.tree, 1, out);
            Ok(true)
        }
        Command::Check { project, all } => {
            let project = Project::open(&project, &files)?;
            let (errors, warnings, not_yet) = problems(&project.problems, all, out);
            *out += &format!(
                "{} ({}): {}, {}, {}\n",
                project.title,
                project.format,
                count(project.pages.len(), "page"),
                count(errors, "error"),
                count(warnings, "warning")
            );
            if not_yet > 0 && !all {
                *out += "Use --all to see where each unsupported feature is used.\n";
            }
            Ok(errors == 0)
        }
        Command::Build { project, output } => {
            let project = Project::open(&project, &files)?;
            let built = site::build(&project, &files, &output)?;
            let errors = project.errors();
            *out += &format!("{} and {} in {}\n", count(built.pages, "page"), count(built.files, "other file"), output.display());
            if errors > 0 {
                *out += &format!("The project has {}. See them with: frames check\n", count(errors, "error"));
            }
            Ok(errors == 0)
        }
        Command::Mv { from, to, within, dry_run } => {
            let plan = relocate::plan(&within, &from, &to)?;
            if !dry_run {
                plan.carry_out()?;
            }
            let verb = if dry_run { "Would move" } else { "Moved" };
            *out += &format!("{verb} {} to {}\n", shown(&plan.from), shown(&plan.to));
            for c in &plan.changes {
                *out += &format!("  {}: {}\n", shown(&c.source.path), count(c.references, "link"));
            }
            problems(&plan.leftovers, true, out);
            *out += &format!("{} read, {} changed\n", count(plan.read, "file"), plan.changes.len());
            Ok(true)
        }
    }
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A path as seen from the current folder, unless that's a long way round.
fn shown(path: &Path) -> String {
    let here = absolute(Path::new(".")).ok().and_then(|here| paths::relative(&here, path));
    here.filter(|p| !p.starts_with("../..")).unwrap_or_else(|| path.display().to_string())
}

fn tree(project: &Project, nodes: &[Node], depth: usize, out: &mut String) {
    for n in nodes {
        let to = match &n.to {
            NodeTo::Page(p, anchor) => {
                let file = shown(&project.pages[*p].file);
                format!("  [{file}{}]", anchor.as_ref().map(|a| format!("#{a}")).unwrap_or_default())
            }
            NodeTo::Heading => String::new(),
            NodeTo::External(address) => format!("  -> {address}"),
            NodeTo::File(file) => format!("  [{}]", shown(file)),
            NodeTo::Missing(file) => format!("  [missing: {}]", shown(file)),
        };
        *out += &format!("{}{}{to}\n", "  ".repeat(depth), n.title);
        tree(project, &n.children, depth + 1, out);
    }
}

/// Lists problems, and says how many of each kind there are.
fn problems(list: &[Problem], all: bool, out: &mut String) -> (usize, usize, usize) {
    let place = |p: &Problem| {
        let place = p.place.map(|(l, c)| format!(":{l}:{c}")).unwrap_or_default();
        format!("{}{place}", shown(&p.file))
    };
    let mut not_yet: BTreeMap<&str, Vec<&Problem>> = BTreeMap::new();
    let (mut errors, mut warnings) = (0, 0);
    for p in list {
        let word = match p.severity {
            Severity::Error => {
                errors += 1;
                "error"
            }
            Severity::Warning => {
                warnings += 1;
                "warning"
            }
            Severity::NotYet => {
                not_yet.entry(&p.message).or_default().push(p);
                continue;
            }
        };
        *out += &format!("{}: {word}: {}\n", place(p), p.message);
    }
    let total = not_yet.values().map(Vec::len).sum();
    for (message, places) in not_yet {
        if all {
            places.iter().for_each(|p| *out += &format!("{}: not supported: {message}\n", place(p)));
        } else {
            let more = if places.len() > 1 { format!(" and {} more", places.len() - 1) } else { String::new() };
            *out += &format!("not supported: {message} ({}{more})\n", place(places[0]));
        }
    }
    (errors, warnings, total)
}
