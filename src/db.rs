use futures::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, to_bson};
use mongodb::options::{AggregateOptions, ClientOptions};
use mongodb::{Client, Database};
use serde_json::Value;
use std::env;
use std::time::{Duration, SystemTime};

pub struct DbConnection {
    db: Option<Database>,
}

impl DbConnection {
    pub async fn new() -> Self {
        let Ok(db) = env::var("MONGODB_DATABASE") else {
            return Self { db: None };
        };
        let Ok(uri) = env::var("MONGODB_URI") else {
            return Self { db: None };
        };
        let client_options = ClientOptions::parse(uri).await.unwrap_or_default();
        match Client::with_options(client_options) {
            Ok(client) => Self {
                db: Some(client.database(&db)),
            },
            Err(_) => Self { db: None },
        }
    }

    pub fn ok(&self) -> bool {
        self.db.is_some()
    }

    pub async fn save(&self, collection: &str, data: Value) {
        let Some(db) = &self.db else {
            return;
        };
        match to_bson(&data) {
            Ok(mut b) => {
                if let Some(doc) = b.as_document_mut() {
                    doc.insert("createdAt", DateTime::now());
                    let collection = db.collection::<Document>(collection);
                    if let Err(r) = collection.insert_one(doc, None).await {
                        eprintln!("{:?}", r);
                    }
                }
            }
            Err(e) => println!("{:?}", e),
        }
    }

    pub async fn aggregate(
        &self,
        collection: &str,
        query: Query,
    ) -> mongodb::error::Result<Vec<Document>> {
        let Some(db) = &self.db else {
            return Ok(Vec::new());
        };
        let options = query.fuzzy.then(|| {
            AggregateOptions::builder()
                .max_time(Duration::from_secs(5))
                .build()
        });
        let collection = db.collection::<Document>(collection);
        let cursor = collection.aggregate(query.pipeline, options).await?;
        cursor.try_collect().await
    }
}

pub struct Query {
    pipeline: Vec<Document>,
    fuzzy: bool,
}

fn like_filter(key: &str, value: &str) -> Result<Document, &'static str> {
    if value.trim().is_empty() || value.contains('\0') || value.chars().nth(64).is_some() {
        return Err("pattern must be 1-64 characters, nonblank and without NUL");
    }
    if let Some(field) = key.strip_prefix("$like.") {
        if field.contains('\0') || field.split('.').any(|s| s.is_empty() || s.starts_with('$')) {
            return Err("invalid field");
        }
        return Ok(doc! {field: {"$regex": value, "$options": "i"}});
    }

    // 全局搜索只检查顶层字符串值，字段名和非字符串值不参与匹配。
    let matches = doc! {"$map": {
        "input": {"$objectToArray": "$$ROOT"},
        "in": {"$cond": [
            {"$eq": [{"$type": "$$this.v"}, "string"]},
            {"$regexMatch": {"input": "$$this.v", "regex": {"$literal": value}, "options": "i"}},
            false
        ]}
    }};
    Ok(doc! {"$expr": {"$anyElementTrue": [matches]}})
}

pub fn build_query(params: Document) -> Result<Query, &'static str> {
    let mut filter = doc! {"createdAt": build_time_filter(&params)};
    let mut likes = Vec::new();
    let mut group = doc! {};
    let mut project = doc! {};
    let mut count = None;
    let mut sort = doc! {"createdAt": -1};
    let mut limit = 100_i64;
    let mut skip = 0_i64;

    for (key, value) in params {
        let Some(val) = value.as_str() else { continue };
        let key = key.as_str();
        if key == "$like" || key.starts_with("$like.") {
            likes.push(like_filter(key, val)?);
            continue;
        }
        match (key, val) {
            (_, "$exists") => {
                filter.insert(key, doc! {"$exists": true});
            }
            (_, "") => {
                if !key.starts_with('$') {
                    filter.insert(key, doc! {"$exists": false});
                }
            }
            (_, "$addToSet") => {
                let field = key.trim_start_matches('$');
                group.insert(field, doc! {"$addToSet": format!("${field}")});
            }
            (_, "$project") => {
                project.insert("_id", 0);
                project.insert(key.trim_start_matches('$'), i32::from(key.starts_with('$')));
            }
            ("$count", _) => count = Some(val.trim_start_matches('$').to_owned()),
            ("$group", _) => {
                if val.contains('%') {
                    group.insert(
                        "_id",
                        doc! {"$dateToString": {
                            "format": val, "date": "$createdAt", "timezone": "Asia/Shanghai"
                        }},
                    );
                } else {
                    group.insert("_id", val);
                }
                group.insert("count", doc! {"$sum": 1});
                sort = doc! {"count": -1};
            }
            ("$sort", _) => {
                let direction = if val.starts_with('$') { 1 } else { -1 };
                sort = doc! {val.trim_start_matches('$'): direction};
            }
            ("$limit", _) => {
                if let Ok(n) = val.parse() {
                    limit = if (1..=1000).contains(&n) { n } else { 10 };
                }
            }
            ("$skip", _) => {
                if let Ok(n @ 1..=1000) = val.parse() {
                    skip = n;
                }
            }
            _ if !key.starts_with('$') => {
                filter.insert(key, val);
            }
            _ => {}
        }
    }
    // 允许同一字段同时存在精确条件和正则条件。
    let fuzzy = !likes.is_empty();
    if fuzzy {
        filter.insert("$and", likes);
    }
    let mut pipeline = vec![doc! {"$match": filter}];
    if let Some(field) = count {
        pipeline.push(doc! {"$count": field});
    } else {
        let grouped = group.contains_key("_id");
        if grouped {
            pipeline.push(doc! {"$group": group});
        }
        pipeline.push(doc! {"$sort": sort});
        if !grouped {
            if project.is_empty() {
                project = doc! {"_id": 0, "createdAt": 0};
            }
            pipeline.push(doc! {"$project": project});
        }
        pipeline.push(doc! {"$limit": limit});
        if skip > 0 {
            pipeline.push(doc! {"$skip": skip});
        }
    }
    Ok(Query { pipeline, fuzzy })
}

fn build_time_filter(params: &Document) -> Document {
    let mut created_at = doc! {};
    if let Ok(v) = params.get_str("$lt")
        && let Ok(n) = v.parse::<i64>()
    {
        created_at.insert("$lt", DateTime::from_millis(1000 * n));
    }
    if let Ok(v) = params.get_str("$gt")
        && let Ok(n) = v.parse::<i64>()
    {
        created_at.insert("$gt", DateTime::from_millis(1000 * n));
        return created_at;
    }
    created_at.insert(
        "$gt",
        DateTime::from_system_time(SystemTime::now() - Duration::new(3600, 0)),
    );
    created_at
}
