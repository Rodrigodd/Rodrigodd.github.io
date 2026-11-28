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
mod serve;

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use clap::{Parser, Subcommand};

use crate::build::BuildOptions;
use crate::diagnostic::MessageFormat;

#[derive(Parser)]
#[command(about = "Build and serve the site")]
struct Cli {
    /// How warnings are printed.
    #[arg(long, value_enum, global = true, default_value_t = MessageFormat::Human)]
    message_format: MessageFormat,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build the site into _site/.
    Build,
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
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let root = Path::new(".");
    let out = Path::new("_site");
    match cli.command {
        Command::Build => {
            let output = build::build(&BuildOptions {
                root,
                out,
                dev_script: None,
            })?;
            for d in &output.diagnostics {
                d.emit(cli.message_format);
            }
            println!("site built into {}", out.display());
        }
        Command::Serve { mut addrs, port } => {
            if addrs.is_empty() {
                addrs.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
            }
            serve::serve(root, out, &addrs, port, cli.message_format)?
        }
    }
    Ok(())
}
