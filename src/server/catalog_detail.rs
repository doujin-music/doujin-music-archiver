//! Local, read-only queries for the album detail screens.

mod biography;
#[cfg(test)]
mod tests;

use super::{
    album_sort, write_json_error, write_response, AlbumPageRequest, MetadataCache, MAX_SEARCH_CHARS,
};
use crate::lyrics::get_lyrics;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

type Query = HashMap<String, String>;

fn field<'a>(query: &'a Query, name: &str) -> Option<&'a str> {
    query
        .get(name)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains('\0') && s.chars().count() <= MAX_SEARCH_CHARS)
}

fn respond(stream: &mut impl Write, result: Result<Option<impl Serialize>>) -> Result<()> {
    match result {
        Ok(Some(value)) => write_response(
            stream,
            200,
            "application/json; charset=utf-8",
            &serde_json::to_vec(&value)?,
        ),
        Ok(None) => write_json_error(stream, 404, "未找到该条目"),
        Err(error) => {
            eprintln!("Catalog detail lookup failed: {error:#}");
            write_json_error(stream, 500, "曲库详情查询失败")
        }
    }
}

pub(super) fn artist(stream: &mut impl Write, path: &Path, query: &Query) -> Result<()> {
    let (Some(provider), Some(id)) = (field(query, "provider"), field(query, "artist_id")) else {
        return write_json_error(stream, 400, "请提供有效的 provider 和 artist_id");
    };
    let role = field(query, "role");
    if role.is_none() && query.get("role").is_some_and(|s| !s.trim().is_empty()) {
        return write_json_error(stream, 400, "role 无效");
    }
    let page = |key: &str, default| query.get(key).map_or(Some(default), |s| s.parse().ok());
    let (Some(limit @ 1..=200), Some(offset)) = (page("limit", 24), page("offset", 0)) else {
        return write_json_error(stream, 400, "limit 应为 1 至 200，offset 应为非负整数");
    };
    let sort = match album_sort(query) {
        Ok(sort) => sort,
        Err(message) => return write_json_error(stream, 400, message),
    };
    let mut result = MetadataCache::open(path).and_then(|cache| {
        cache.artist_page(
            provider,
            id,
            role,
            AlbumPageRequest {
                sort,
                limit,
                offset,
            },
        )
    });
    if let Ok(Some(page)) = &mut result {
        if let Err(error) = biography::supplement(path, &mut page.artist) {
            eprintln!("Warning: optional artist biography unavailable: {error:#}");
        }
    }
    respond(stream, result)
}

pub(super) fn related(stream: &mut impl Write, path: &Path, query: &Query) -> Result<()> {
    let (Some(provider), Some(id)) = (field(query, "provider"), field(query, "album_id")) else {
        return write_json_error(stream, 400, "请提供有效的 provider 和 album_id");
    };
    let result = MetadataCache::open(path).and_then(|cache| cache.related_albums(provider, id));
    respond(stream, result)
}

pub(super) fn releases(stream: &mut impl Write, path: &Path, query: &Query) -> Result<()> {
    let (Some(provider), Some(id)) = (field(query, "provider"), field(query, "album_id")) else {
        return write_json_error(stream, 400, "请提供有效的 provider 和 album_id");
    };
    let result = MetadataCache::open(path).and_then(|cache| cache.album_releases(provider, id));
    respond(stream, result)
}

pub(super) fn lyrics(stream: &mut impl Write, path: &Path, query: &Query) -> Result<()> {
    let (Some(provider), Some(id)) = (field(query, "provider"), field(query, "album_id")) else {
        return write_json_error(stream, 400, "请提供有效的 provider 和 album_id");
    };
    let position = |key: &str| field(query, key)?.parse::<u32>().ok().filter(|n| *n > 0);
    let (Some(disc), Some(track)) = (position("disc_number"), position("track_number")) else {
        return write_json_error(stream, 400, "disc_number 和 track_number 应为正整数");
    };
    let result =
        MetadataCache::open(path).and_then(|cache| get_lyrics(&cache, provider, id, disc, track));
    respond(stream, result.map(Some))
}
