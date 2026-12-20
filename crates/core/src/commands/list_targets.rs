use anyhow::Result;
use psf_stacking::db::Database;
use psf_stacking::ids::ProjectId;
use psf_stacking::utils::truncate_string;
use rusqlite::Connection;

pub fn list_targets(conn: &Connection, project_identifier: &str) -> Result<()> {
    let db = Database::new(conn);

    let project_id: ProjectId = if let Ok(id) = project_identifier.parse::<ProjectId>() {
        id
    } else {
        psf_stacking::db::projects::id_by_name(&db, project_identifier)?
    };

    let targets = psf_stacking::db::targets::with_stats(&db, project_id)?;

    println!(
        "{:<10} {:<30} {:<10} {:<15} {:<15} {:<10} {:<10} {:<10}",
        "ID", "Name", "Active", "RA", "Dec", "Images", "Accepted", "Rejected"
    );
    println!("{:-<120}", "");

    for (target, image_count, accepted_count, rejected_count) in targets {
        println!(
            "{:<10} {:<30} {:<10} {:<15.6} {:<15.6} {:<10} {:<10} {:<10}",
            target.id,
            truncate_string(&target.name, 30),
            if target.active { "Yes" } else { "No" },
            target.ra.unwrap_or(0.0),
            target.dec.unwrap_or(0.0),
            image_count,
            accepted_count,
            rejected_count
        );
    }

    Ok(())
}
