"""Fill missing Horizon translations with Google Translate; review a sample afterward.

Run from the repository root: python tools/translate_horizon.py --fetch --apply
Only missing English source strings from the bundled catalogs are sent.
"""

import concurrent.futures
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "crates/horizon-client/assets/horizon/lang"
CACHE_DIR = Path(os.environ.get("LOCALAPPDATA", Path.home() / ".cache")) / "Temp/opencode"
TEMP = CACHE_DIR / "horizon-localize.cache.json"
LANGUAGES = {
    "fr_fr": "fr", "de_de": "de", "pt_br": "pt-BR", "pt_pt": "pt-PT",
    "ja_jp": "ja", "zh_cn": "zh-CN", "zh_tw": "zh-TW", "it_it": "it",
    "ru_ru": "ru", "ko_kr": "ko", "pl_pl": "pl", "uk_ua": "uk",
    "nl_nl": "nl", "tr_tr": "tr", "id_id": "id", "ar_sa": "ar",
    "vi_vn": "vi", "sv_se": "sv", "cs_cz": "cs", "fi_fi": "fi",
    "ro_ro": "ro", "hu_hu": "hu", "el_gr": "el", "th_th": "th",
    "da_dk": "da", "no_no": "no", "he_il": "he", "hi_in": "hi",
    "af_za": "af", "az_az": "az",
    "ba_ru": "ba", "be_by": "be", "bg_bg": "bg", "bs_ba": "bs",
    "br_fr": "br", "ca_es": "ca", "cv_cu": "cv", "cy_gb": "cy", "eo_uy": "eo",
    "et_ee": "et", "eu_es": "eu", "fa_ir": "fa", "fil_ph": "tl",
    "fo_fo": "fo", "fur_it": "fur", "fy_nl": "fy", "ga_ie": "ga", "gd_gb": "gd", "gl_es": "gl",
    "haw_us": "haw", "hr_hr": "hr", "hy_am": "hy",
    "ig_ng": "ig", "is_is": "is", "jv_id": "jw", "ka_ge": "ka",
    "kk_kz": "kk", "kn_in": "kn", "ky_kg": "ky", "la_la": "la",
    "lb_lu": "lb", "li_li": "li", "lmo": "lmo", "lo_la": "lo", "lt_lt": "lt",
    "lv_lv": "lv", "mk_mk": "mk", "mn_mn": "mn", "ms_my": "ms",
    "mt_mt": "mt", "nl_be": "nl-BE", "nn_no": "nn", "oc_fr": "oc", "sah_sah": "sah",
    "se_no": "se", "sk_sk": "sk", "sl_si": "sl", "so_so": "so",
    "sq_al": "sq", "sr_sp": "sr", "szl": "szl", "ta_in": "ta",
    "tl_ph": "tl", "tt_ru": "tt", "ur_pk": "ur", "uz_uz": "uz",
    "val_es": "ca-valencia", "vec_it": "vec", "yi_de": "yi", "yo_ng": "yo", "zh_hk": "zh-HK",
}
INHERITED = {
    "de_at": "de_de", "de_ch": "de_de", "fr_ca": "fr_fr", "fr_ch": "fr_fr",
    "es_ar": "es_es", "es_cl": "es_es", "es_ec": "es_es", "es_mx": "es_es",
    "es_uy": "es_es", "es_ve": "es_es",
}
PRINTF = re.compile(r"%[0-9$.]*[sdf%]")
NAMES = re.compile(
    r"%[0-9$.]*[sdf%]|https?://\S+|\b(?:Minecraft|Horizon|DualSense|Steam Deck|Steam|"
    r"Xbox|PlayStation|Nintendo|Discord|Vulkan|OpenGL|DirectX|Metal|WebGPU|FPS|HUD|GUI|"
    r"FOV|VRAM|MSAA|SMAA|TAA|FXAA|WGSL|HDR|SDR|GPU|CPU|LAN|RAM|RGB|NBT|JSON|UUID)\b"
    r"|\b(?:Ctrl|Alt|Shift|Cmd|Win)(?:\+[A-Za-z0-9]+)+\b"
)
MARKER = re.compile(r"ZV(\d{3})VZ", re.I)
LINE = re.compile(r"^QX(\d{3})XQ$", re.I)
SAFE = re.compile(r"[A-Za-z]{2}")
COMMAND = re.compile(r"(?<![\w:])/[a-z]+(?: |$)|`|§|\r|\n")


def read(path):
    return json.loads(path.read_bytes())


def protect(text):
    replacements = []

    def token(match):
        marker = f"ZV{len(replacements):03}VZ"
        replacements.append(match.group())
        return marker

    return NAMES.sub(token, text.strip()), replacements


def translate(batch, lang):
    snippets = [protect(text) for text in batch]
    query = snippets[0][0] if len(batch) == 1 else "\n".join(
        f"QX{i:03}XQ\n{text}" for i, (text, _) in enumerate(snippets)
    )
    params = dict(client="gtx", sl="en", tl=lang, dt="t", q=query)
    url = "https://translate.googleapis.com/translate_a/single?" + urllib.parse.urlencode(params)
    for attempt in range(3):
        try:
            with urllib.request.urlopen(url, timeout=14) as response:
                payload = json.load(response)
            translated = "".join(part[0] or "" for part in payload[0])
            break
        except (OSError, ValueError) as error:
            if isinstance(error, urllib.error.HTTPError) and error.code in (400, 403):
                return {}
            if attempt == 2:
                return {}
            time.sleep(attempt + 1)

    groups = {}
    index = None
    for line in translated.splitlines():
        match = LINE.fullmatch(line.strip())
        if match:
            index = int(match[1])
            if index in groups:
                return {}
            groups[index] = []
        elif index is not None:
            groups[index].append(line)
    if len(batch) == 1:
        groups = {0: translated.splitlines()}
    elif list(groups) != list(range(len(batch))):
        # Retry the two halves when the service rewrites a record separator.
        middle = len(batch) // 2
        return translate(batch[:middle], lang) | translate(batch[middle:], lang)

    results = {}
    for i, original in enumerate(batch):
        value = " ".join(groups[i]).strip()
        _, replacements = snippets[i]
        indices = [int(match[1]) for match in MARKER.finditer(value)]
        if sorted(indices) != list(range(len(replacements))) or re.search(r"QX\d|ZV\d", MARKER.sub("", value), re.I):
            continue
        value = MARKER.sub(lambda match: replacements[int(match[1])], value)
        if not value or value.casefold() == original.strip().casefold():
            continue
        if value.count("<") != original.count("<") or value.count(">") != original.count(">"):
            continue
        if PRINTF.findall(value) != PRINTF.findall(original):
            continue
        if len(value) > max(60, len(original) * 4) or not any(c.isalpha() for c in value):
            continue
        left = original[: len(original) - len(original.lstrip())]
        right = original[len(original.rstrip()) :]
        results[original] = left + value + right
    return results


def shared_labels():
    source = (ROOT.parents[3] / "horizon-client-core/src/lang.rs").read_text(encoding="utf-8")
    section = source.split("const SHARED_LABELS:", 1)[1].split("];", 1)[0]
    return dict(re.findall(r'\(\s*"([^"]+)",\s*"([^"]+)"\s*,?\s*\)', section))


def candidates(base, catalogs):
    shared = shared_labels()
    vanilla_root = ROOT.parents[4] / "resources/assets/minecraft/lang"
    for code, lang in LANGUAGES.items():
        local = catalogs[code]
        vanilla_path = vanilla_root / f"{code}.json"
        vanilla = read(vanilla_path) if vanilla_path.exists() else {}
        missing = {
            key: value
            for key, value in base.items()
            if key not in local
            and not vanilla.get(shared.get(key))
            and SAFE.search(value)
            and not COMMAND.search(value)
        }
        yield code, lang, missing


def make_batches(items):
    batch = []
    size = 0
    for item in items:
        cost = len(urllib.parse.quote(protect(item)[0])) + 22
        if batch and size + cost > 3550:
            yield batch
            batch, size = [], 0
        batch.append(item)
        size += cost
    if batch:
        yield batch


def prepare(base, catalogs):
    cache = read(TEMP) if TEMP.exists() else {}
    jobs = []
    for code, lang, missing in candidates(base, catalogs):
        cache.setdefault(code, {})
        texts = dict.fromkeys(missing.values())
        jobs.extend((code, lang, batch) for batch in make_batches(x for x in texts if x not in cache[code]))
    print(f"Fetching translations in {len(jobs)} batches", flush=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
        futures = {pool.submit(translate, batch, lang): code for code, lang, batch in jobs}
        for i, future in enumerate(concurrent.futures.as_completed(futures), 1):
            cache[futures[future]].update(future.result())
            if i % 40 == 0:
                print(f"{i}/{len(jobs)} batches", flush=True)
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    TEMP.write_text(json.dumps(cache, ensure_ascii=False), encoding="utf-8")


def install(base, catalogs):
    cache = read(TEMP)
    selected = {}
    for code, _, missing in candidates(base, catalogs):
        translations = cache.get(code, {})
        hits = {key: translations[value] for key, value in missing.items() if value in translations}
        if hits:
            selected[code] = hits
    count = sum(map(len, selected.values()))
    unsupported = sorted(
        code for code in catalogs.keys() - LANGUAGES.keys() - INHERITED.keys()
        if base.keys() - catalogs[code].keys()
    )
    print(f"Selected {count} missing entries in {len(selected)} locales.")
    print(f"No separate translation target configured for: {', '.join(unsupported)}")
    changes = {}
    for code, entries in selected.items():
        path = ROOT / f"{code}.json"
        raw = path.read_bytes()
        newline = b"\r\n" if b"\r\n" in raw else b"\n"
        endings = raw.rstrip()
        close = endings.rindex(b"}")
        existing = endings[:close].rstrip()
        assert all(key not in catalogs[code] and PRINTF.findall(value) == PRINTF.findall(base[key])
                   for key, value in entries.items())
        addition = json.dumps(entries, ensure_ascii=False, indent=2).encode("utf-8").splitlines()[1:-1]
        content = existing + b"," + newline + newline.join(addition) + newline + b"}" + raw[len(endings):]
        assert json.loads(content) == catalogs[code] | entries
        changes[path] = content
    if "--apply" in sys.argv:
        for path, content in changes.items():
            path.write_bytes(content)
        print(f"Installed {count} entries.")


if __name__ == "__main__":
    catalogs = {path.stem: read(path) for path in ROOT.glob("*.json")}
    base = catalogs["en_us"]
    if "--fetch" in sys.argv:
        prepare(base, catalogs)
    if "--fetch" not in sys.argv or "--apply" in sys.argv:
        install(base, catalogs)
