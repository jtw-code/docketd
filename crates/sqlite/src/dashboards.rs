//! Layouts are portable definitions. Resolve saved searches at display time
//! using the reader's own visible views. Never store results or credentials.
use crate::{auth, identities, views};
use anyhow::{bail, ensure, Context, Result};
use docketed_core::{
    model::{Dashboard, GroupBy, Operation, WidgetKind},
    required, Conflict,
};
use docketed_storage::auth::{Access, Forbidden};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(super) fn list(db: &Connection, owner: Option<&str>) -> Result<Vec<Dashboard>> {
    let mut statement = db.prepare(
        "SELECT id,owner,name,revision,columns,widgets,
                (SELECT json_group_array(viewer ORDER BY viewer)
                    FROM dashboard_shares WHERE dashboard_id=d.id)
           FROM dashboards d
          WHERE ?1 IS NULL OR owner=?1 OR id IN
                (SELECT dashboard_id FROM dashboard_shares WHERE viewer=?1)
          ORDER BY owner,name",
    )?;
    let mut rows = statement.query([owner])?;
    let mut dashboards = Vec::new();
    while let Some(row) = rows.next()? {
        dashboards.push(Dashboard {
            id: row.get(0)?,
            owner: row.get(1)?,
            name: row.get(2)?,
            revision: row.get(3)?,
            columns: row.get(4)?,
            widgets: serde_json::from_str(&row.get::<_, String>(5)?)?,
            shared_with: super::array(row, 6)?,
        });
    }
    Ok(dashboards)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn validate(layout: &Dashboard) -> Result<()> {
    let title = |s: &str| required(s, 100) && s == s.trim();
    ensure!(
        valid_id(&layout.id) && layout.revision > 0,
        "Invalid dashboard ID or revision"
    );
    ensure!(
        title(&layout.name),
        "Choose a dashboard name of 1–100 bytes"
    );
    ensure!(
        matches!(layout.columns, 1 | 2),
        "Choose one or two dashboard columns"
    );
    ensure!(
        (1..=24).contains(&layout.widgets.len()),
        "Choose 1–24 widgets"
    );
    for item in &layout.widgets {
        ensure!(title(&item.title), "Choose widget titles of 1–100 bytes");
        ensure!(
            item.search.is_some() != item.view_id.is_some(),
            "Choose a search or a saved view for each widget"
        );
        if let Some(id) = &item.view_id {
            ensure!(valid_id(id), "Invalid saved view ID");
        }
        let grouping = match item.kind {
            WidgetKind::Count | WidgetKind::Table => item.group_by.is_none(),
            WidgetKind::Bar | WidgetKind::Pie => matches!(
                item.group_by,
                Some(GroupBy::Project | GroupBy::Priority | GroupBy::Status | GroupBy::Assignee)
            ),
        };
        ensure!(
            grouping,
            "Only charts require a grouping of project, priority, status or assignee"
        );
    }
    Ok(())
}

fn persist(
    db: &Connection,
    layout: &Dashboard,
    existing: Option<&Dashboard>,
    restoring: bool,
) -> Result<()> {
    validate(layout)?;
    views::validate_recipients(db, &layout.owner, &layout.shared_with, |id| {
        Ok(restoring || existing.is_some_and(|d| d.shared_with.iter().any(|p| p == id)))
    })?;
    let widgets = serde_json::to_string(&layout.widgets)?;
    let result = if let Some(previous) = existing {
        db.execute(
            "UPDATE dashboards SET name=?,revision=?,columns=?,widgets=?
              WHERE id=? AND owner=? AND revision=?",
            params![
                layout.name,
                layout.revision,
                layout.columns,
                widgets,
                layout.id,
                layout.owner,
                previous.revision
            ],
        )
    } else {
        db.execute(
            "INSERT INTO dashboards(id,owner,name,revision,columns,widgets)
                 VALUES(?,?,?,?,?,?)",
            params![
                layout.id,
                layout.owner,
                layout.name,
                layout.revision,
                layout.columns,
                widgets
            ],
        )
    };
    match result {
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            bail!("A dashboard with this name already exists")
        }
        Err(error) => return Err(error.into()),
        Ok(0) => bail!("Dashboard no longer available"),
        Ok(_) => (),
    }
    db.execute(
        "DELETE FROM dashboard_shares WHERE dashboard_id=?",
        [&layout.id],
    )?;
    let mut insert =
        db.prepare_cached("INSERT INTO dashboard_shares(dashboard_id,viewer) VALUES(?,?)")?;
    for recipient in &layout.shared_with {
        insert.execute(params![layout.id, recipient])?;
    }
    Ok(())
}

pub(super) fn restore(db: &Connection, layout: &Dashboard) -> Result<()> {
    ensure!(
        identities::get(db, &layout.owner)?.owner_id.is_none(),
        "Only people can own dashboards"
    );
    // Deleted view IDs and DQL from older clients remain recoverable.
    persist(db, layout, None, true)
}

pub(super) fn write(db: &Connection, op: Operation, access: &Access) -> Result<Value> {
    let owner = &access.actor.owner_id;
    ensure!(
        identities::require_active(db, owner)?.owner_id.is_none(),
        "Only people can own dashboards"
    );
    let visible = match &access.projects {
        Some(scope) => auth::visible_users(db, scope, owner)?,
        None => Vec::new(),
    };
    let existing = |id: &str, expected: i64| -> Result<Dashboard> {
        let layout = list(db, Some(owner))?
            .into_iter()
            .find(|d| d.id == id && d.owner == *owner)
            .ok_or(Forbidden)?;
        ensure!(
            access.dashboard_visible(&layout, &visible)
                && (layout.shared_with.is_empty() || access.can_share_views()),
            Forbidden
        );
        ensure!(layout.revision == expected, Conflict(layout.revision));
        Ok(layout)
    };
    match op {
        Operation::DeleteDashboard(input) => {
            existing(&input.id, input.expected_revision)?;
            ensure!(
                db.execute(
                    "DELETE FROM dashboards WHERE id=? AND owner=? AND revision=?",
                    params![input.id, owner, input.expected_revision]
                )? == 1,
                "Dashboard no longer available"
            );
            Ok(json!({"deleted":input.id}))
        }
        Operation::SaveDashboard(input) => {
            let previous = match (input.id, input.expected_revision) {
                (None, None) => None,
                (Some(id), Some(expected)) => Some(existing(&id, expected)?),
                _ => bail!("Supply both id and expected_revision to edit an existing dashboard"),
            };
            let (id, revision) = match &previous {
                Some(d) => (
                    d.id.clone(),
                    d.revision
                        .checked_add(1)
                        .context("Dashboard revision exhausted")?,
                ),
                None => (
                    db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?,
                    1,
                ),
            };
            let mut layout = Dashboard {
                id,
                revision,
                owner: owner.clone(),
                name: input.name.trim().into(),
                columns: input.columns,
                widgets: input.widgets,
                shared_with: input.shared_with.unwrap_or_else(|| {
                    previous
                        .as_ref()
                        .map(|d| d.shared_with.clone())
                        .unwrap_or_default()
                }),
            };
            layout.shared_with.sort_unstable();
            for widget in &mut layout.widgets {
                widget.title = widget.title.trim().into();
            }
            ensure!(access.dashboard_visible(&layout, &visible), Forbidden);
            // Newly added references must be visible to the creator. A view
            // deleted or unshared later must not block unrelated layout edits.
            let references: Vec<_> = layout
                .widgets
                .iter()
                .filter_map(|w| w.view_id.as_ref())
                .filter(|id| {
                    !previous
                        .as_ref()
                        .is_some_and(|d| d.widgets.iter().any(|w| w.view_id.as_ref() == Some(id)))
                })
                .collect();
            if !references.is_empty() {
                let allowed = views::list(db, owner)?;
                ensure!(
                    references.into_iter().all(|id| allowed
                        .iter()
                        .any(|view| view.id == *id && access.view_visible(view, &visible))),
                    Forbidden
                );
            }
            persist(db, &layout, previous.as_ref(), false)?;
            Ok(json!(layout))
        }
        _ => bail!("Expected a dashboard mutation"),
    }
}
