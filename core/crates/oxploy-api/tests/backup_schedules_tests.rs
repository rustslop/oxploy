#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
#[path = "common/mod.rs"]
mod common;
use common::tenants::tenants;
use common::*;

use axum::http::StatusCode;
use oxploy_infra::db::entities::backup;
use oxploy_jobs::automation_config::{
    ApplyOptions, apply_document, document_to_toml, export_entry, parse_document,
};
use sea_orm::EntityTrait;
use serde_json::json;

#[tokio::test]
async fn one_service_has_two_schedules_each_with_its_own_folder() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let org = &t.a;

    let mut ids = Vec::new();
    for schedule in ["0 3 * * *", "0 4 * * 0"] {
        let body = json!({
            "service_type": "postgres", "service_id": org.postgres, "schedule": schedule,
        });
        let created = expect(
            &t.state,
            "POST",
            "/backups",
            &org.token,
            Some(&body.to_string()),
            StatusCode::OK,
        )
        .await;
        ids.push(created["id"].as_str().expect("id").to_owned());
    }

    let mut folders = Vec::new();
    for id in &ids {
        let row =
            backup::Entity::find_by_id(id.clone()).one(&t.state.db).await.unwrap().expect("row");
        folders.push(oxploy_jobs::backup::schedule_folder(
            &row.app_name,
            &row.prefix,
            "postgres",
            &row.backup_id,
        ));
    }
    assert_ne!(folders[0], folders[1]);
}

#[tokio::test]
async fn applying_an_export_keeps_both_schedules_of_a_service() {
    if skip_without_database().await {
        return;
    }

    let t = tenants().await;
    let org = &t.a;
    let mut entries = Vec::new();
    for schedule in ["0 3 * * *", "0 4 * * 0"] {
        let body = json!({
            "service_type": "postgres", "service_id": org.postgres, "schedule": schedule,
            "destination_id": org.destination,
        });
        let created = expect(
            &t.state,
            "POST",
            "/backups",
            &org.token,
            Some(&body.to_string()),
            StatusCode::OK,
        )
        .await;
        let id = created["id"].as_str().expect("id");
        entries.push(export_entry(&t.state.db, "backup", id).await.unwrap());
    }

    let exported = oxploy_domain::automation::ResourceDocument::new(entries);
    let doc = parse_document(&document_to_toml(&exported).unwrap()).unwrap();
    let opts = ApplyOptions { organization_id: None, owner_user_id: org.user_id.clone() };
    let report = Box::pin(apply_document(&t.state.db, &doc, &opts)).await;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(report.created.is_empty(), "{:?}", report.created);

    for (entry, schedule) in doc.resources.iter().zip(["0 3 * * *", "0 4 * * 0"]) {
        let id = entry.id.clone().expect("id");
        let row = backup::Entity::find_by_id(id).one(&t.state.db).await.unwrap().expect("row");
        assert_eq!(row.schedule, schedule);
    }
}

#[tokio::test]
async fn one_schedule_of_a_database_archives_its_wal() {
    if skip_without_database().await {
        return;
    }
    let t = tenants().await;
    let org = &t.a;
    let body = |wal: bool| {
        json!({
            "service_type": "postgres", "service_id": org.postgres, "schedule": "0 3 * * *",
            "destination_id": org.destination, "wal_archiving": wal,
        })
        .to_string()
    };
    let token = Some(org.token.as_str());
    let (status, first) = call(&t.state, "POST", "/backups", token, Some(&body(true))).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, value) = call(&t.state, "POST", "/backups", token, Some(&body(true))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    let (status, second) = call(&t.state, "POST", "/backups", token, Some(&body(false))).await;
    assert_eq!(status, StatusCode::OK, "{second}");

    let on = json!({ "wal_archiving": true }).to_string();
    let uri = |row: &serde_json::Value| format!("/backups/{}", row["id"].as_str().unwrap());
    let (status, value) = call(&t.state, "PATCH", &uri(&second), token, Some(&on)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    let (status, value) = call(&t.state, "PATCH", &uri(&first), token, Some(&on)).await;
    assert_eq!(status, StatusCode::OK, "{value}");
}
