"""Fetch attributed Wikipedia introductions for exact MusicBrainz artists."""

import json
import re
from time import sleep
from typing import Final
from urllib.parse import urlencode

from bio_http import Biography, FetchError, get_json

_MBID: Final = re.compile(r"[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}")
_ENTITY: Final = re.compile(r"https?://www\.wikidata\.org/entity/(Q[1-9][0-9]*)")
_WIKIS: Final = ("zh", "ja", "en")
_BATCH_SIZE: Final = 20
_PAUSE: Final = 1


def _rows(payload: dict[str, object], section: str, key: str) -> list[object]:
    if "error" in payload or "continue" in payload:
        raise FetchError("维基查询出错或返回部分结果")
    container = payload.get(section)
    if isinstance(container, dict):
        records = container.get(key)
        if isinstance(records, list):
            return records
    raise FetchError(f"维基响应缺少 {section}.{key} 数组")


def _validate_text(text: str) -> str:
    if "\0" in text:
        raise FetchError("维基文本含有空字符")
    try:
        text.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise FetchError("维基文本含有无效字符") from exc
    return text


def _value(row: dict[str, object], key: str) -> str:
    match row.get(key):
        case {"value": str(value)} if value:
            return _validate_text(value)
        case _:
            raise FetchError(f"Wikidata 返回的 {key} 无效")


def _sitelinks(ids: list[str]) -> dict[str, tuple[str, dict[str, str]]]:
    # Keep unmatched items in the OPTIONAL join. An MBID linked twice is
    # ambiguous even if just one of its items has a Wikipedia article.
    literals = " ".join(json.dumps(mbid) for mbid in ids)
    sites = {f"https://{lang}.wikipedia.org/": lang for lang in _WIKIS}
    urls = " ".join(f"<{site}>" for site in sites)
    query = f"""SELECT ?id ?item ?site ?title WHERE {{
        VALUES ?id {{ {literals} }}
        ?item wdt:P434 ?id.
        OPTIONAL {{
            VALUES ?site {{ {urls} }}
            ?article schema:about ?item; schema:isPartOf ?site; schema:name ?title.
        }}
    }}"""
    params = urlencode({"format": "json", "query": query})
    result = get_json(f"https://query.wikidata.org/sparql?{params}")
    matches: dict[str, tuple[str, dict[str, str]]] = {}
    conflicts: set[str] = set()
    for row in _rows(result, "results", "bindings"):
        if not isinstance(row, dict):
            raise FetchError("Wikidata 关联结果格式错误")
        mbid = _value(row, "id")
        item = _ENTITY.fullmatch(_value(row, "item"))
        if mbid not in ids or item is None:
            raise FetchError("Wikidata 返回未请求的艺人或无效编号")
        qid = item.group(1)
        previous, links = matches.setdefault(mbid, (qid, {}))
        if previous != qid:
            conflicts.add(mbid)
        if "site" not in row and "title" not in row:
            continue
        lang = sites.get(_value(row, "site"))
        title = _value(row, "title")
        if lang is None or "|" in title:
            raise FetchError("Wikidata 返回无效的百科站点或页面名")
        if links.setdefault(lang, title) != title:
            conflicts.add(mbid)
    for mbid in conflicts:
        del matches[mbid]
    return matches


def _introductions(lang: str, titles: dict[str, str]) -> dict[str, Biography]:
    base = f"https://{lang}.wikipedia.org/w"
    params = urlencode(
        {
            "action": "query",
            "format": "json",
            "formatversion": 2,
            "maxlag": 5,
            "titles": "|".join(titles.values()),
            "prop": "extracts|pageprops|info",
            "ppprop": "wikibase_item|disambiguation",
            "exintro": 1,
            "explaintext": 1,
            "exlimit": _BATCH_SIZE,
        }
    )
    sleep(_PAUSE)
    result = get_json(f"{base}/api.php?{params}")
    pages = _rows(result, "query", "pages")
    if not pages:
        raise FetchError("Wikipedia 未返回所请求的页面")
    found: dict[str, Biography] = {}
    for page in pages:
        if not isinstance(page, dict) or not isinstance(page.get("title"), str):
            raise FetchError("Wikipedia 页面格式错误")
        if "missing" in page or "invalid" in page or "redirect" in page:
            continue
        if page.get("ns") != 0:
            continue
        props = page.get("pageprops", {})
        if not isinstance(props, dict):
            raise FetchError("Wikipedia 页面属性格式错误")
        qid = props.get("wikibase_item")
        if "disambiguation" in props or not isinstance(qid, str):
            continue
        if titles.get(qid) != page["title"]:
            continue
        raw = page.get("extract")
        revision = page.get("lastrevid")
        if not isinstance(raw, str) or type(revision) is not int or revision <= 0:
            raise FetchError("Wikipedia 页面缺少摘要或修订号")
        if text := raw.strip():
            url = f"{base}/index.php?oldid={revision}"
            found[qid] = Biography(_validate_text(text), url, lang)
    return found


def fetch_musicbrainz(ids: list[str]) -> dict[str, Biography | None]:
    """Resolve up to 20 MBIDs, preferring Chinese, Japanese, then English.

    Return None per unresolved artist. Raise ValueError on invalid input
    or FetchError on an upstream failure so the entire batch can retry.
    """
    if not ids:
        return {}
    if len(ids) > _BATCH_SIZE or not all(_MBID.fullmatch(mbid) for mbid in ids):
        raise ValueError("每批最多 20 个标准 MusicBrainz 艺人编号")
    matches = _sitelinks(ids)
    results: dict[str, Biography | None] = dict.fromkeys(ids)
    for lang in _WIKIS:
        titles = {
            qid: links[lang]
            for mbid, (qid, links) in matches.items()
            if results[mbid] is None and lang in links
        }
        if not titles:
            continue
        found = _introductions(lang, titles)
        for mbid, (qid, _) in matches.items():
            if qid in found:
                results[mbid] = found[qid]
    return results
