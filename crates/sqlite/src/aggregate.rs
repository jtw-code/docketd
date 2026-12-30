use docketed_core::model::GroupBy;

// The search CTE emits exactly one row per matched ticket. Relationships,
// labels, notes and activity are all tested using EXISTS.
pub(super) fn sql(group: Option<GroupBy>) -> String {
    let key = match group {
        None => return "SELECT NULL, count(*) FROM filtered".into(),
        Some(GroupBy::Project) => "project",
        Some(GroupBy::Status) => "status",
        Some(GroupBy::Priority) => "priority",
        Some(GroupBy::Creator) => "json_extract(created_by,'$.id')",
        Some(GroupBy::Assignee) => "assignee_id",
        Some(GroupBy::Day) => "date(created)",
        // Shift Sunday back six days before advancing to the next Monday.
        Some(GroupBy::Week) => "date(created,'-6 days','weekday 1')",
        Some(GroupBy::Month) => "strftime('%Y-%m',created)",
    };
    include_str!("aggregate.sql").replace("{key}", key)
}

#[cfg(test)]
mod tests {
    use super::super::{aggregate, search, tests::store};
    use super::*;
    use anyhow::Result;
    use docketed_core::model::{Aggregate, Search};
    use rusqlite::Connection;
    use serde_json::{json, Value};

    fn counts(
        db: &Connection,
        filters: Value,
        group_by: Option<GroupBy>,
        scope: Option<&[String]>,
    ) -> Result<Value> {
        let search: Search = serde_json::from_value(filters)?;
        let query = search
            .dql
            .as_deref()
            .map(docketed_query::parse)
            .transpose()?;
        let buckets = aggregate(db, Aggregate { search, group_by }, query, scope)?;
        Ok(json!(buckets
            .into_iter()
            .map(|b| (b.key, b.count))
            .collect::<Vec<_>>()))
    }

    #[test]
    fn counts_equal_matching_ids_before_paging() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        for filters in [
            json!({}),
            json!({"query":"auth"}),
            json!({"query":"app-2"}),
            json!({"dql":"label IN (auth, docs) OR project = DOC ORDER BY id DESC"}),
            json!({"dql":"note.author = agent AND note.kind = research","has_commit":true}),
            json!({"dql":"project = DOC OR status = Done","query":"proxy"}),
            json!({"query":"missing"}),
        ] {
            let mut s: Search = serde_json::from_value(filters.clone())?;
            let query = s.dql.as_deref().map(docketed_query::parse).transpose()?;
            s.limit = Some(100);
            let rows = search(&db, s, query, None)?;
            let mut paged = filters.clone();
            paged["offset"] = json!(9999);
            paged["limit"] = json!(1);
            assert_eq!(
                counts(&db, paged, None, None)?,
                json!([[null, rows.len()]]),
                "{filters}"
            );
        }
        assert_eq!(
            counts(
                &db,
                json!({"project":"ABSENT"}),
                Some(GroupBy::Status),
                None
            )?,
            json!([])
        );
        Ok(())
    }

    #[test]
    fn scope_cannot_be_widened_by_or_exact_ids_or_duplicate_grants() -> Result<()> {
        let store = store()?;
        let db = store.connection()?;
        let app = ["APP".to_owned(), "APP".to_owned()];
        let q = "project = DOC OR status = Done";
        let filters = json!({"dql":q});
        assert_eq!(
            counts(&db, filters.clone(), Some(GroupBy::Project), Some(&app))?,
            json!([["APP", 1]])
        );
        assert_eq!(
            counts(&db, filters.clone(), None, Some(&[]))?,
            json!([[null, 0]])
        );
        assert_eq!(
            counts(&db, json!({"project":"DOC"}), None, Some(&app))?,
            json!([[null, 0]])
        );
        let s: Search = serde_json::from_value(filters)?;
        assert!(search(&db, s.clone(), Some(docketed_query::parse(q)?), Some(&[]))?.is_empty());
        let hits = search(&db, s, Some(docketed_query::parse(q)?), Some(&app))?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "APP-2");
        db.execute(
            "UPDATE tickets SET description='See DOC-1' WHERE id='APP-10'",
            [],
        )?;
        let by_id: Search = serde_json::from_value(json!({"query":"DOC-1"}))?;
        assert_eq!(search(&db, by_id.clone(), None, None)?[0].id, "DOC-1");
        assert_eq!(search(&db, by_id, None, Some(&app))?[0].id, "APP-10");
        assert_eq!(
            counts(
                &db,
                json!({"query":"DOC-1"}),
                Some(GroupBy::Project),
                Some(&app)
            )?,
            json!([["APP", 1]])
        );
        Ok(())
    }

    #[test]
    fn buckets_use_creation_time_in_utc_and_stable_identity_ids() -> Result<()> {
        use GroupBy::*;
        let store = store()?;
        let db = store.connection()?;
        db.execute_batch("
            INSERT INTO identities VALUES
              ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','Taylor',NULL,NULL,1,1),
              ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','Taylor',NULL,NULL,0,1);
            UPDATE tickets SET created='2025-12-28T23:59:59.999Z',assignee_id='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE id='APP-2';
            UPDATE tickets SET created='2025-12-29T00:00:00Z',assignee_id='bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' WHERE id='APP-10';
            UPDATE tickets SET created='2025-12-31T23:30:00-01:00' WHERE id='DOC-1';
            UPDATE tickets SET created_by=json_object('id',assignee_id,'owner_id',assignee_id,'origin','human') WHERE project='APP';
        ")?;
        let identity_counts = json!([
            [null, 1],
            ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", 1],
            ["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", 1]
        ]);
        let rows = |group| counts(&db, json!({}), Some(group), None);
        assert_eq!(rows(Assignee)?, identity_counts);
        assert_eq!(rows(Creator)?, identity_counts);
        assert_eq!(rows(Project)?, json!([["APP", 2], ["DOC", 1]]));
        assert_eq!(
            rows(Status)?,
            json!([["Backlog", 1], ["Blocked", 1], ["Done", 1]])
        );
        assert_eq!(
            rows(Priority)?,
            json!([["High", 1], ["Normal", 1], ["Urgent", 1]])
        );
        assert_eq!(
            rows(Day)?,
            json!([["2025-12-28", 1], ["2025-12-29", 1], ["2026-01-01", 1]])
        );
        assert_eq!(rows(Week)?, json!([["2025-12-22", 1], ["2025-12-29", 2]]));
        assert_eq!(rows(Month)?, json!([["2025-12", 2], ["2026-01", 1]]));
        Ok(())
    }
}
