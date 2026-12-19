//! projectm-inventory: creates or updates the inventory database from a presets folder, without
//! rendering anything. The launcher does the same through the library; this is for development.

use clap::Parser;
use projectm_inventory::{Inventory, scan};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Create or update the launcher's inventory database from a presets folder")]
struct Args {
    /// Presets folder
    #[arg(long, default_value = "/usr/share/projectM/presets")]
    presets: PathBuf,
    /// Folder for inventory.db and the previews; the launcher uses ~/.local/share/projectm-launcher
    #[arg(long)]
    data_dir: PathBuf,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let scan = scan(&args.presets);
    if scan.folder_missing {
        // The launcher deactivates every preset in this case; here it's more likely a typo.
        eprintln!("presets folder not found: {}", args.presets.display());
        return ExitCode::FAILURE;
    }
    match Inventory::open(&args.data_dir).and_then(|mut inventory| inventory.apply_scan(&scan)) {
        Ok(changes) => {
            println!(
                "{}",
                json!({
                    "presets": scan.presets.len(),
                    "added": changes.added,
                    "changed": changes.changed,
                    "reactivated": changes.reactivated,
                    "deactivated": changes.deactivated,
                    "unreadable": scan.unreadable,
                })
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
