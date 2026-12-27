"""Read native artist biographies without following external profile links."""

import re
from types import MappingProxyType
from typing import Final

from bio_http import Biography, FetchError, get_json

_HOSTS: Final = MappingProxyType(
    {"vocadb": "vocadb.net", "touhoudb": "touhoudb.com", "utaitedb": "utaitedb.net"}
)
_ARTIST_ID: Final = re.compile(r"[1-9][0-9]{0,19}")
_MAX_ID: Final = (1 << 64) - 1


def _retired(entry: dict[str, object]) -> bool:
    deleted = entry.get("deleted")
    merged = entry.get("mergedTo")
    if deleted is not None and not isinstance(deleted, bool):
        raise FetchError("艺人资料的 deleted 字段无效")
    if merged is not None and (type(merged) is not int or merged < 0):
        raise FetchError("艺人资料的 mergedTo 字段无效")
    return deleted is True or (merged is not None and merged > 0)


def fetch_native(provider: str, artist_id: str) -> Biography | None:
    """Return the original profile text, or None for empty or retired entries.

    Raise FetchError on transport errors, mismatched IDs or malformed data.
    """
    if not _ARTIST_ID.fullmatch(artist_id) or int(artist_id) > _MAX_ID:
        raise FetchError("艺人编号必须是正整数")
    if provider == "bangumi":
        endpoint = f"https://api.bgm.tv/v0/persons/{artist_id}"
        source = f"https://bgm.tv/person/{artist_id}"
        field = "summary"
    else:
        host = _HOSTS.get(provider)
        if host is None:
            raise FetchError(f"不支持的艺人资料来源 {provider}")
        endpoint = f"https://{host}/api/artists/{artist_id}?fields=Description,WebLinks"
        source = f"https://{host}/Ar/{artist_id}"
        field = "description"

    entry = get_json(endpoint)
    returned_id = entry.get("id")
    if type(returned_id) is not int or str(returned_id) != artist_id:
        raise FetchError(f"{provider} 返回的艺人编号与请求的 {artist_id} 不符")
    if _retired(entry):
        return None
    text = entry.get(field)
    if text is None:
        return None
    if not isinstance(text, str) or "\x00" in text:
        raise FetchError(f"{provider} 艺人 {artist_id} 的 {field} 字段无效")
    # JSON escapes may contain unpaired surrogates that SQLite rejects.
    try:
        text.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise FetchError(f"{provider} 艺人 {artist_id} 的简介包含无效字符") from exc
    return Biography(text, source) if text.strip() else None
