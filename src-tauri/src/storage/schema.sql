-- Format and trigger policy follow .agents/decisions.md.
PRAGMA application_id = 1179796019;
PRAGMA user_version = 1;

CREATE TABLE folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK(length(trim(name)) > 0),
    position INTEGER NOT NULL DEFAULT 0,
    layout TEXT NOT NULL DEFAULT 'article' CHECK(layout IN ('article','social','image','podcast','notification')),
    origin TEXT NOT NULL DEFAULT 'local' CHECK(origin IN ('local','remote')),
    remote_id INTEGER NULL,
    summary_mode TEXT NOT NULL DEFAULT 'inherit' CHECK(summary_mode IN ('inherit','on','off')),
    translate_mode TEXT NOT NULL DEFAULT 'inherit' CHECK(translate_mode IN ('inherit','on','off')),
    collapsed INTEGER NOT NULL DEFAULT 0 CHECK(collapsed IN (0,1)),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE UNIQUE INDEX idx_folders_remote_id ON folders(remote_id) WHERE remote_id IS NOT NULL;
CREATE TABLE feeds (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    folder_id INTEGER NULL REFERENCES folders(id) ON DELETE SET NULL,
    feed_url TEXT NOT NULL UNIQUE,
    feed_url_norm TEXT NOT NULL,
    site_url TEXT NULL,
    title TEXT NOT NULL,
    fetched_title TEXT NOT NULL,
    title_custom TEXT NULL,
    favicon_url TEXT NULL,
    origin TEXT NOT NULL DEFAULT 'local' CHECK(origin IN ('local','remote')),
    active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)),
    remote_id INTEGER NULL,
    lifecycle_version INTEGER NOT NULL DEFAULT 0 CHECK(lifecycle_version >= 0),
    fetch_generation INTEGER NOT NULL DEFAULT 0 CHECK(fetch_generation >= 0),
    layout TEXT NOT NULL DEFAULT 'inherit' CHECK(layout IN ('inherit','article','social','image','podcast','notification')),
    fetch_policy TEXT NOT NULL DEFAULT 'inherit' CHECK(fetch_policy IN ('inherit','remote','direct')),
    summary_mode TEXT NOT NULL DEFAULT 'inherit' CHECK(summary_mode IN ('inherit','on','off')),
    translate_mode TEXT NOT NULL DEFAULT 'inherit' CHECK(translate_mode IN ('inherit','on','off')),
    etag TEXT NULL,
    last_modified TEXT NULL,
    last_fetched_at_ms INTEGER NULL,
    fail_count INTEGER NOT NULL DEFAULT 0 CHECK(fail_count >= 0),
    next_retry_at_ms INTEGER NULL,
    fetch_error TEXT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK(fetch_policy <> 'remote' OR remote_id IS NOT NULL)
);
CREATE UNIQUE INDEX idx_feeds_remote_id ON feeds(remote_id) WHERE remote_id IS NOT NULL;
CREATE INDEX idx_feeds_folder ON feeds(folder_id,active);
CREATE INDEX idx_feeds_url_norm ON feeds(feed_url_norm);
CREATE INDEX idx_feeds_due ON feeds(active,next_retry_at_ms,last_fetched_at_ms);
CREATE TABLE contents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    identity TEXT NOT NULL UNIQUE,
    extraction_source TEXT NOT NULL CHECK(extraction_source IN ('rss','readability')),
    fulltext_extracted INTEGER NOT NULL DEFAULT 0 CHECK(fulltext_extracted IN (0,1)),
    content_html TEXT NULL,
    body_text TEXT NOT NULL DEFAULT '',
    text_len INTEGER NOT NULL DEFAULT 0 CHECK(text_len >= 0),
    images_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(images_json)),
    image_count INTEGER NOT NULL DEFAULT 0 CHECK(image_count >= 0),
    revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE TABLE articles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    feed_id INTEGER NOT NULL REFERENCES feeds(id) ON DELETE CASCADE,
    source_guid TEXT NULL,
    remote_id INTEGER NULL,
    remote_origin_feed_id INTEGER NULL,
    first_source TEXT NOT NULL DEFAULT 'direct' CHECK(first_source IN ('direct','remote')),
    url TEXT NULL,
    url_norm TEXT NULL,
    title TEXT NOT NULL,
    title_norm TEXT NOT NULL,
    author TEXT NULL,
    summary TEXT NULL,
    image_url TEXT NULL,
    image_source TEXT NOT NULL DEFAULT 'rss' CHECK(image_source IN ('rss','page')),
    enclosure_url TEXT NULL,
    enclosure_url_norm TEXT NULL,
    enclosure_mime TEXT NULL,
    duration_sec INTEGER NULL CHECK(duration_sec >= 0),
    published_at_ms INTEGER NOT NULL,
    published_at_source TEXT NOT NULL CHECK(published_at_source IN ('feed','feed_clamped','inferred_fetch')),
    first_seen_at_ms INTEGER NOT NULL,
    fetched_at_ms INTEGER NOT NULL,
    is_read INTEGER NOT NULL DEFAULT 0 CHECK(is_read IN (0,1)),
    is_starred INTEGER NOT NULL DEFAULT 0 CHECK(is_starred IN (0,1)),
    read_version INTEGER NOT NULL DEFAULT 0 CHECK(read_version >= 0),
    star_version INTEGER NOT NULL DEFAULT 0 CHECK(star_version >= 0),
    content_id INTEGER NULL REFERENCES contents(id),
    rss_content_id INTEGER NULL REFERENCES contents(id),
    display_origin TEXT NOT NULL DEFAULT 'direct' CHECK(display_origin IN ('direct','remote','readability')),
    images_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(images_json)),
    image_count INTEGER NOT NULL DEFAULT 0 CHECK(image_count >= 0),
    media_revision INTEGER NOT NULL DEFAULT 0 CHECK(media_revision >= 0),
    ai_epoch INTEGER NOT NULL DEFAULT 0 CHECK(ai_epoch >= 0),
    body_retention_since_ms INTEGER NULL
);
CREATE UNIQUE INDEX idx_articles_guid ON articles(feed_id,source_guid) WHERE source_guid IS NOT NULL;
CREATE UNIQUE INDEX idx_articles_remote_id ON articles(remote_id) WHERE remote_id IS NOT NULL;
CREATE INDEX idx_articles_url_norm ON articles(feed_id,url_norm) WHERE url_norm IS NOT NULL;
CREATE INDEX idx_articles_title_time ON articles(feed_id,title_norm,published_at_ms);
CREATE INDEX idx_articles_feed_published ON articles(feed_id,published_at_ms DESC,id DESC);
CREATE INDEX idx_articles_published ON articles(published_at_ms DESC,id DESC);
CREATE INDEX idx_articles_unread ON articles(is_read,published_at_ms DESC,id DESC) WHERE is_read = 0;
CREATE INDEX idx_articles_starred ON articles(is_starred,published_at_ms DESC,id DESC) WHERE is_starred = 1;
CREATE INDEX idx_articles_retention ON articles(body_retention_since_ms,id) WHERE body_retention_since_ms IS NOT NULL;
CREATE INDEX idx_articles_content ON articles(content_id);
CREATE INDEX idx_articles_rss_content ON articles(rss_content_id);
CREATE TABLE article_aliases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    feed_id INTEGER NOT NULL REFERENCES feeds(id) ON DELETE CASCADE,
    article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('guid','url_norm')),
    value TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(feed_id,kind,value,article_id)
);
CREATE UNIQUE INDEX idx_alias_guid_unique ON article_aliases(feed_id,value) WHERE kind = 'guid';
CREATE INDEX idx_alias_article ON article_aliases(article_id);
CREATE TABLE ai_artifacts (
    article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    product TEXT NOT NULL CHECK(product IN ('summary','translation')),
    content TEXT NOT NULL,
    signature TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(article_id,product)
);
CREATE TABLE ai_segments (
    article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    product TEXT NOT NULL CHECK(product IN ('summary','translation')),
    signature TEXT NOT NULL,
    segment_index INTEGER NOT NULL CHECK(segment_index >= 0),
    content TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY(article_id,product,signature,segment_index)
);
CREATE TABLE sync_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    article_id INTEGER NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    account_generation INTEGER NOT NULL,
    field TEXT NOT NULL CHECK(field IN ('read','star')),
    desired_state INTEGER NOT NULL CHECK(desired_state IN (0,1)),
    status TEXT NOT NULL CHECK(status IN ('awaiting_binding','pending','retry_wait','failed','expired')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts >= 0),
    last_error TEXT NULL,
    last_error_class TEXT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(article_id,field)
);
CREATE INDEX idx_sync_queue_status ON sync_queue(account_generation,status,updated_at_ms,id);
CREATE TABLE subscription_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_generation INTEGER NOT NULL,
    account_key TEXT NOT NULL,
    action TEXT NOT NULL CHECK(action IN ('subscribe','edit','unsubscribe')),
    feed_url TEXT NOT NULL,
    feed_url_norm TEXT NOT NULL,
    remote_id INTEGER NULL,
    resolved_remote_id INTEGER NULL,
    desired_title TEXT NULL,
    desired_folder TEXT NULL,
    prev_folder TEXT NULL,
    stage TEXT NOT NULL DEFAULT 'pending' CHECK(stage IN ('pending','remote_created')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','local_only')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts >= 0),
    last_error TEXT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);
CREATE INDEX idx_subscription_outbox_url ON subscription_outbox(account_key,feed_url_norm,id);
CREATE INDEX idx_subscription_outbox_status ON subscription_outbox(account_generation,status,id);
CREATE TABLE tombstones (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_key TEXT NOT NULL DEFAULT '',
    entity_kind TEXT NOT NULL CHECK(entity_kind IN ('feed','folder')),
    entity_key TEXT NOT NULL,
    remote_id INTEGER NULL,
    deleted_at_ms INTEGER NOT NULL,
    UNIQUE(account_key,entity_kind,entity_key)
);
CREATE TABLE sync_cursors (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_ms INTEGER NOT NULL);
CREATE VIRTUAL TABLE articles_fts USING fts5(doc,tokenize='trigram',detail=none,content='',contentless_delete=1);

CREATE TRIGGER articles_fts_insert AFTER INSERT ON articles BEGIN
    INSERT INTO articles_fts(rowid,doc) VALUES(NEW.id,lower(NEW.title || ' ' || coalesce(NEW.summary,'') || ' ' || coalesce((SELECT body_text FROM contents WHERE id=NEW.content_id),'')));
END;
CREATE TRIGGER articles_fts_delete AFTER DELETE ON articles BEGIN
    DELETE FROM articles_fts WHERE rowid=OLD.id;
END;
CREATE TRIGGER articles_fts_update AFTER UPDATE OF title,summary,content_id ON articles BEGIN
    DELETE FROM articles_fts WHERE rowid=NEW.id;
    INSERT INTO articles_fts(rowid,doc) VALUES(NEW.id,lower(NEW.title || ' ' || coalesce(NEW.summary,'') || ' ' || coalesce((SELECT body_text FROM contents WHERE id=NEW.content_id),'')));
END;
CREATE TRIGGER contents_fts_update AFTER UPDATE OF body_text ON contents BEGIN
    DELETE FROM articles_fts WHERE rowid IN (SELECT id FROM articles WHERE content_id=NEW.id);
    INSERT INTO articles_fts(rowid,doc) SELECT id,lower(title || ' ' || coalesce(summary,'') || ' ' || NEW.body_text) FROM articles WHERE content_id=NEW.id;
END;
CREATE TRIGGER articles_recycle_delete AFTER DELETE ON articles BEGIN
    DELETE FROM contents WHERE id IN (OLD.content_id,OLD.rss_content_id) AND NOT EXISTS(SELECT 1 FROM articles WHERE content_id=contents.id OR rss_content_id=contents.id);
END;
CREATE TRIGGER articles_recycle_update AFTER UPDATE OF content_id,rss_content_id ON articles BEGIN
    DELETE FROM contents WHERE id IN (OLD.content_id,OLD.rss_content_id) AND NOT EXISTS(SELECT 1 FROM articles WHERE content_id=contents.id OR rss_content_id=contents.id);
END;
CREATE TRIGGER articles_remote_origin_invalidate AFTER UPDATE OF remote_id,feed_id ON articles
WHEN OLD.remote_id IS NOT NEW.remote_id OR OLD.feed_id IS NOT NEW.feed_id BEGIN
    UPDATE articles SET remote_origin_feed_id=NULL WHERE id=NEW.id;
END;
CREATE TRIGGER feeds_remote_origin_invalidate AFTER UPDATE OF remote_id,lifecycle_version,active,feed_url,origin ON feeds
WHEN OLD.remote_id IS NOT NEW.remote_id OR OLD.lifecycle_version IS NOT NEW.lifecycle_version OR OLD.active IS NOT NEW.active OR OLD.feed_url IS NOT NEW.feed_url OR OLD.origin IS NOT NEW.origin BEGIN
    UPDATE articles SET remote_origin_feed_id=NULL WHERE feed_id=NEW.id;
END;
CREATE TRIGGER feeds_lifecycle_advance AFTER UPDATE OF remote_id,active,feed_url,origin ON feeds
WHEN (OLD.remote_id IS NOT NEW.remote_id OR OLD.active IS NOT NEW.active OR OLD.feed_url IS NOT NEW.feed_url OR OLD.origin IS NOT NEW.origin) AND OLD.lifecycle_version=NEW.lifecycle_version BEGIN
    SELECT CASE WHEN OLD.lifecycle_version=9223372036854775807 THEN RAISE(ABORT,'source lifecycle overflow') END;
    UPDATE feeds SET lifecycle_version=lifecycle_version+1 WHERE id=NEW.id;
END;
CREATE TRIGGER articles_retention_insert AFTER INSERT ON articles
WHEN NEW.is_read=1 AND NEW.is_starred=0 AND (NEW.content_id IS NOT NULL OR NEW.rss_content_id IS NOT NULL) BEGIN
    UPDATE articles SET body_retention_since_ms=coalesce(NEW.body_retention_since_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) WHERE id=NEW.id;
END;
CREATE TRIGGER articles_retention_update AFTER UPDATE OF is_read,is_starred,content_id,rss_content_id ON articles BEGIN
    UPDATE articles SET body_retention_since_ms=CASE WHEN NEW.is_read=1 AND NEW.is_starred=0 AND (NEW.content_id IS NOT NULL OR NEW.rss_content_id IS NOT NULL) THEN coalesce(OLD.body_retention_since_ms,CAST(unixepoch('subsec') * 1000 AS INTEGER)) ELSE NULL END WHERE id=NEW.id;
END;
