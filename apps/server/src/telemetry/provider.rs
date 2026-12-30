//! Time one repository call at the storage boundary. The wrapper records
//! neither arguments nor values and delegates all transactions intact.
use super::metrics;
use anyhow::Result;
use docketed_core::{model::*, Conflict};
use docketed_storage::{
    auth::{Access, AuthStore, Manage, OidcLogin},
    ArchiveStore, IdentityRepository, Outcome, ProjectRepository, TicketRepository,
    TransactionalWriter, ViewRepository,
};
use serde_json::Value;
use std::{sync::Arc, time::Instant};

pub(crate) struct Observed<T>(pub Arc<T>);

macro_rules! observe {
    ($contract:ident {$( $call:ident($($arg:ident:$ty:ty),*) -> $output:ty; )*})=>{
        impl<T:$contract+Send+Sync> $contract for Observed<T> {
            $(fn $call(&self,$($arg:$ty),*)->Result<$output>{
                let start=Instant::now();
                let result=self.0.$call($($arg),*);
                metrics::database(start.elapsed(),result.is_err(),result.as_ref().is_err_and(|err|err.is::<Conflict>()));
                result
            })*
        }
    };
}

observe!(ProjectRepository {
    projects()->Vec<Project>;
});
observe!(IdentityRepository {
    identities()->Vec<Identity>;
    visible_users(access:&Access)->Vec<Identity>;
});
observe!(ViewRepository {
    saved_views(owner:&str)->Vec<SavedView>;
    dashboards(owner:&str)->Vec<Dashboard>;
});
observe!(TicketRepository {
    labels(scope:Option<&[String]>)->Vec<String>;
    target_versions(scope:Option<&[String]>)->Vec<String>;
    reviews()->i64;
    detail(lookup:Lookup)->Detail;
    search(search:Search,query:Option<docketed_query::Query>,scope:Option<&[String]>)->Vec<Hit>;
    aggregate(aggregate:Aggregate,query:Option<docketed_query::Query>,scope:Option<&[String]>)->Vec<Bucket>;
});
observe!(TransactionalWriter {
    record(access:&Access,activity:&docketed_storage::audit::Activity,outcome:&'static str)->();
    write(operation:Operation,access:&Access)->Outcome;
});
observe!(ArchiveStore {
    export()->Archive;
    restore(archive:Archive)->i64;
});
observe!(AuthStore {
    oauth(op:docketed_storage::auth::OAuth)->Value;
    oidc_sync(op:docketed_storage::auth::SyncAction)->();
    oidc_jobs(devices:bool)->Vec<docketed_storage::auth::SyncJob>;
    configure_oidc(issuer:Option<&str>,enforced:bool)->();
    oidc_login(login:OidcLogin,request_id:Option<u128>)->Value;
    enrolled()->bool;
    enroll(name:&str,secret:&str)->();
    authenticate_request(secret:&str,request_id:Option<u128>)->Access;
    revalidate(access:&Access)->();
    manage_request(secret:&str,op:Manage,request_id:Option<u128>)->Value;
});
