use anyhow::Result;
use psf_stacking::db::Database;
use psf_stacking::ids::ImageId;
use psf_stacking::models::GradingStatus;
use rusqlite::Connection;

pub fn update_grade(
    conn: &Connection,
    image_id: ImageId,
    status_str: &str,
    reason: Option<String>,
) -> Result<()> {
    let db = Database::new(conn);

    // Parse status
    let status = match status_str.to_lowercase().as_str() {
        "pending" => GradingStatus::Pending,
        "accepted" => GradingStatus::Accepted,
        "rejected" => GradingStatus::Rejected,
        _ => {
            return Err(anyhow::anyhow!(
                "Invalid status: {}. Use pending, accepted, or rejected",
                status_str
            ))
        }
    };

    // Validate reason for rejected status
    if matches!(status, GradingStatus::Rejected) && reason.is_none() {
        return Err(anyhow::anyhow!(
            "Rejection reason is required when setting status to rejected"
        ));
    }

    // Update the grading status
    psf_stacking::db::grades::set(&db, image_id, status, reason.as_deref())?;

    println!(
        "Successfully updated image {} to status: {}",
        image_id, status_str
    );
    if let Some(r) = reason {
        println!("Rejection reason: {}", r);
    }

    Ok(())
}
