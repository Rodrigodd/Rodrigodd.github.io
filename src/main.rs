mod build;
mod code_source;
mod config;
mod content;
mod diagnostic;
mod feed;
mod footnotes;
mod highlight;
mod markdown;
mod reading_time;
mod run_console;
mod serve;

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};

use crate::build::BuildOptions;
use crate::diagnostic::MessageFormat;

#[derive(Parser)]
#[command(about = "Build and serve the site")]
struct Cli {
    /// How warnings are printed.
    #[arg(long, value_enum, global = true, default_value_t = MessageFormat::Human)]
    message_format: MessageFormat,

    /// Don't minify the generated CSS, keeping it readable.
    #[arg(long, global = true)]
    no_minify: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the site into _site/.
    Build {
        /// Fail if the build has any warnings, after printing them (the site
        /// is still written).
        #[arg(long)]
        deny_warnings: bool,
    },
    /// Build, serve the site and rebuild it on changes.
    Serve {
        /// Address to listen on, e.g. `0.0.0.0` for all IPv4 interfaces, or
        /// `::` for all IPv6 (and, on most systems, IPv4) interfaces; can be
        /// repeated [default: 127.0.0.1]
        #[arg(long = "bind", value_name = "IP")]
        addrs: Vec<IpAddr>,
        /// Port to listen on.
        #[arg(long, default_value_t = 4000)]
        port: u16,
    },
    /// Run the commands of `console` code blocks with a `source`, and update
    /// their output in the posts (see `src/run_console.rs`).
    Console {
        /// The posts to update.
        #[arg(required = true)]
        posts: Vec<PathBuf>,
        /// Don't write the posts, only print a diff of the changes, and fail
        /// if there are any.
        #[arg(long)]
        check: bool,
        /// Only run the block whose opening fence is at this line.
        #[arg(long)]
        line: Option<usize>,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let root = Path::new(".");
    let out = Path::new("_site");
    match cli.command {
        Command::Build { deny_warnings } => {
            let output = build::build(&BuildOptions {
                root,
                out,
                dev_script: None,
                minify: !cli.no_minify,
            })?;
            for d in &output.diagnostics {
                d.emit(cli.message_format);
            }
            println!("site built into {}", out.display());
            let n = output.diagnostics.len();
            if deny_warnings && n > 0 {
                let s = if n == 1 { "" } else { "s" };
                anyhow::bail!("{n} warning{s} found, and `--deny-warnings` was given");
            }
        }
        Command::Serve { mut addrs, port } => {
            if addrs.is_empty() {
                addrs.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
            }
            serve::serve(root, out, &addrs, port, cli.message_format, !cli.no_minify)?
        }
        Command::Console { posts, check, line } => {
            let config = config::Config::load(&root.join("site.toml"))?;
            let opts = run_console::RunOptions {
                check,
                line,
                projects_dir: config.console_projects_dir,
            };
            let mut changed = 0;
            for post in &posts {
                changed += run_console::run_post(post, root, &opts)?;
            }
            if check && changed > 0 {
                anyhow::bail!("the output of {changed} block(s) changed");
            }
            eprintln!("{changed} block(s) changed");
        }
    }
    Ok(())
}
