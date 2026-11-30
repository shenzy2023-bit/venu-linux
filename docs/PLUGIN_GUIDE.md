# Venu Eklenti (Plugin) Oluşturma Rehberi

Venu eklentisi bir klasördür: bir `plugin.json` ve çalıştırılabilir bir giriş betiği.
Venu betiği çalıştırır, stdin'e tek bir JSON istek yazar, stdout'tan tek bir JSON
yanıt okur. Eklenti hiçbir şey çizmez; pill, pod, panel widget'ları ve isteğe bağlı
bir toast tarif eder. Çizimi Venu kendi temasında ve kendi dilinde yapar, bu yüzden
eklenti her temada yerel görünür.

Bu rehber sıfırdan çalışan bir eklentiye götürür. Her alanın ayrıntısı için
[plugins.md](plugins.md), çalışan örnekler için `examples/plugins/` içindeki
`system-pulse` (POSIX shell) ve `weather-demo` (Python 3).

İçindekiler:

1. 1 Dakikada İlk Eklentin
2. Adım Adım Bash Eklentisi (`poll` modu)
3. Adım Adım Python Eklentisi + Dinamik Ayar Formu (`settings_schema`)
4. Push Modu ile Anlık Veri Gönderme
5. Deklaratif Widget Kataloğu & İkonlar
6. Güvenlik Sınırları, Hata Yönetimi ve İpuçları

---

## Bölüm 1 — 1 Dakikada İlk Eklentin

### Klasör yapısı

Venu iki yere bakar (sırayla):

```
~/.config/venu/plugins/<id>/          # kullanıcı eklentileri ($XDG_CONFIG_HOME varsa o)
/usr/share/venu/plugins/<id>/         # paketle gelen eklentiler, daha düşük öncelik
├── plugin.json                       # manifest, zorunlu
└── run.sh                            # giriş betiği, çalıştırılabilir olmalı
```

- Yalnızca bu klasörlerin **birinci seviye alt klasörleri** taranır.
- Aynı `<id>` hem kullanıcı hem sistem klasöründe varsa **kullanıcı klasörü kazanır**.
- `plugin.json` olmayan klasör sessizce yok sayılır.
- `plugin.json` var ama manifest/giriş noktası kullanılamıyorsa eklenti atlanır ve
  stderr'e bir satır yazılır (`journalctl --user -u venu -f` ile görünür).

### Komut satırı

```bash
venu --plugins new <id>        # ~/.config/venu/plugins/<id>/ iskelesini yazar
venu --plugins list            # ID, VERSION, MODE, STATE, DIRECTORY
venu --plugins enable <id>     # eklentiyi açar
venu --plugins disable <id>    # eklentiyi kapatır
venu --plugins reload          # çalışan Venu'ya klasörleri yeniden taratır
```

| Komut | Ne yapar |
|---|---|
| `venu --plugins new <id>` | `plugin.json` + `run.sh` (mod `0755`) yazar. Klasör zaten varsa üzerine yazmaz, hata verir. |
| `venu --plugins list` | Kurulu eklentileri `ID VERSION MODE STATE DIRECTORY` başlığıyla listeler. Genel anahtar kapalıysa bunu da not eder. |
| `venu --plugins enable <id>` | `plugins.disabled_ids` listesinden id'yi çıkarır, `~/.config/venu/config.json`'a kaydeder, çalışan Venu'ya haber verir. |
| `venu --plugins disable <id>` | id'yi `plugins.disabled_ids` içine ekler ve kaydeder. |
| `venu --plugins reload` | Çalışan Venu'ya `PluginsReload` kontrol komutu gönderir. Venu kapalıysa `no running Venu instance to reload` hatası verir. |

`enable`/`disable` config'i atomik yazar; Venu kapalıysa değişiklik bir sonraki
açılışta uygulanır. İki komut da id'yi yazmadan önce doğrular.

### Hot-reload

Venu, kullanıcı eklenti klasörünü (`notify` ile) **özyinelemeli** izler; varsa
sistem klasörünü de. Bir `plugin.json` veya `run.sh` kaydedildiğinde eklenti
yeniden taranır; arka arkaya gelen dosya olayları tek bir taramada birleştirilir.
Yani düzenle-kaydet döngüsünde Venu'yu yeniden başlatmanız gerekmez.

İki istisna:

- Klasör Venu açılırken **yoksa** izleyici kurulmaz. Klasörü sonradan oluşturduysanız
  `venu --plugins reload` veya Ayarlar → Eklentiler → **Tümünü Yenile** kullanın.
- Silme veya taşıma sonrası liste hemen güncellenmezse aynı komutla taramayı
  zorlayın.

### İlk eklenti, 4 komut

```bash
venu --plugins new nabiz
$EDITOR ~/.config/venu/plugins/nabiz/run.sh
venu --plugins reload
venu --plugins list
```

İskele şu hazır değerlerle gelir: `icon: "sparkle"`, `mode: "poll"`,
`interval_secs: 60`, `timeout_ms: 3000`,
`capabilities: ["slide", "pod", "actions"]`. `run.sh` geçerli bir yanıt döndürür,
yani ilk `reload`'dan sonra eklenti çentikte görünür.

Eklenti, `slide` yeteneği ve bir `pill` döndürdüğü anda karusele girer: çentiği
kaydırın (açıkken ←/→), yerleşik slaytların sonuncusundan sonra eklenti yüzü gelir.

---

## Bölüm 2 — Adım Adım Bash Eklentisi (`poll` modu)

`poll` modunda Venu, her `interval_secs` saniyede giriş betiğini **bir kez**
çalıştırır: stdin'e bir istek yazar, stdout'tan bir yanıt okur, süreç biter. Normal
ve en dayanıklı mod budur.

### 1. Klasör

```bash
mkdir -p ~/.config/venu/plugins/nabiz
cd ~/.config/venu/plugins/nabiz
```

### 2. `plugin.json`

```json
{
  "api_version": 1,
  "id": "nabiz",
  "name": { "en": "Pulse", "tr": "Nabız" },
  "version": "0.1.0",
  "description": { "en": "Load and memory.", "tr": "Yük ve bellek." },
  "icon": "stats",
  "entry": "run.sh",
  "mode": "poll",
  "interval_secs": 5,
  "timeout_ms": 2000,
  "capabilities": ["slide", "pod", "actions"]
}
```

`name` ve `description` düz string de olabilir (`"name": "Pulse"`). `id`, klasör
adıyla aynı olmak zorundadır ve `[a-z0-9_-]{1,48}` kuralına uyar.
`preferred_width` / `preferred_height` bilgi amaçlıdır; panelin ölçüsünü bugün Venu
belirler.

### 3. `run.sh`

```sh
#!/bin/sh
set -eu

# Venu stdin'e tek bir JSON yazar. Kabukta JSON ayrıştırıcı yok; bu eklentinin
# umursadığı tek alan olan action_id'yi küçük bir sed ile çekiyoruz.
request=$(cat 2>/dev/null || true)
action=$(printf '%s' "$request" \
  | sed -n 's/.*"action_id"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
  | head -n 1)

load1=$(awk '{ printf "%.2f", $1 }' /proc/loadavg 2>/dev/null || echo "0.00")
mem_pct=$(awk '
  /MemTotal/     { total = $2 }
  /MemAvailable/ { avail = $2 }
  END { if (total > 0) printf "%d", (total - avail) * 100 / total; else printf "0" }
' /proc/meminfo)
mem_fraction=$(awk -v pct="$mem_pct" 'BEGIN { printf "%.2f", pct / 100 }')

if [ "$action" = "refresh" ]; then
  note="Elle yenilendi."
else
  note="Her 5 saniyede yenilenir."
fi

cat <<JSON
{
  "api_version": 1,
  "status": "ok",
  "pill": {
    "title": "Nabız",
    "subtitle": "load $load1",
    "icon": "stats",
    "badge": "$mem_pct%"
  },
  "pod": {
    "label": "RAM $mem_pct%",
    "icon": "stats",
    "progress": $mem_fraction,
    "active": false
  },
  "panel": [
    { "type": "heading", "text": "Sistem nabzı" },
    { "type": "row", "gap": 12, "children": [
      { "type": "metric", "label": "Load 1m", "value": "$load1" },
      { "type": "metric", "label": "RAM", "value": "$mem_pct", "unit": "%" }
    ] },
    { "type": "progress", "label": "Bellek kullanımı", "fraction": $mem_fraction },
    { "type": "text", "text": "$note", "muted": true },
    { "type": "button", "id": "refresh", "label": "Yenile", "icon": "refresh", "style": "accent" }
  ]
}
JSON
```

### 4. Çalıştırılabilir yap

```bash
chmod +x ~/.config/venu/plugins/nabiz/run.sh
```

`run.sh` çalıştırılabilir değilse keşif yine de onu kabul eder (dosya var ve klasörün
içinde), ama ilk çalıştırma `could not be started: Permission denied` ile başarısız
olur ve hata kartı görünür.

### 5. Terminalde anında test

Venu'yu hiç açmadan, elle bir istek besleyin:

```bash
echo '{"api_version":1,"event":"render"}' | ~/.config/venu/plugins/nabiz/run.sh
```

Tek bir JSON nesnesi basmalı. `action` olayını da deneyin:

```bash
echo '{"api_version":1,"event":"action","action_id":"refresh"}' \
  | ~/.config/venu/plugins/nabiz/run.sh
```

Çıktıdaki `panel` içindeki metin (`Elle yenilendi.`) değişiyorsa eklenti doğru
çalışıyor.

### 6. Venu'ya tanıt

```bash
venu --plugins reload
venu --plugins list
```

### Gelen istek (`PluginRequest`)

stdin'e yazılan JSON'un tamamı şu alanlardan oluşur:

```json
{"api_version":1,"event":"render","settings":{},"lang":"tr","theme":"Dark"}
```

Butona basıldığında `event` değişir:

```json
{"api_version":1,"event":"action","action_id":"refresh","payload":null,"settings":{"city":"Ankara"},"lang":"tr","theme":"Dark"}
```

| Alan | Tip | Not |
|---|---|---|
| `api_version` | sayı | Her zaman `1`. |
| `event` | string | `"render"` veya `"action"`. |
| `action_id` | string | Yalnızca `event == "action"`. Butonun `id`'si veya `list_item`'ın `action_id`'si. |
| `payload` | herhangi / `null` | Yalnızca `action` olayında; Venu bugün `null` gönderir. |
| `settings` | nesne | Kullanıcının kaydettiği ayarlar. Boş olabilir — varsayılanları eklenti uygular. |
| `lang` | string | `"en"` veya `"tr"`. |
| `theme` | string | `"Dark"`, `"Light"`, `"Frosted"`, `"Transparent"`, `"Blurred"`, `"Acrylic"`. |

### Dönen yanıt (`PluginResponse`)

`api_version` dışındaki her alan isteğe bağlıdır; sadece pod üreten bir eklenti
panel tarif etmek zorunda değil.

```json
{
  "api_version": 1,
  "status": "ok",
  "pill": { "title": "Nabız", "subtitle": "load 0.42", "icon": "stats", "badge": "73%" },
  "pod": { "label": "RAM 73%", "icon": "stats", "progress": 0.73, "active": false },
  "panel": [{ "type": "heading", "text": "Sistem nabzı" }],
  "toast": { "title": "Bellek", "body": "Kullanım %73", "icon": "bell", "duration_ms": 4000 }
}
```

| Alan | Tip | Not |
|---|---|---|
| `status` | `"ok"` \| `"loading"` \| `{"error": "mesaj"}` | `loading` panelde bekleme yer tutucusunu gösterir. |
| `pill` | nesne | `title` zorunlu; `icon`, `subtitle`, `badge` isteğe bağlı, `accent` = `[r,g,b,a]` (0–1, lineer RGBA; bugün çizimde kullanılmıyor). |
| `pod` | nesne | `label` zorunlu; `icon`, `progress` (0–1), `active` (bool). |
| `panel` | dizi | Widget düğümleri (Bölüm 5). |
| `toast` | nesne | `title` + `body` zorunlu; `icon`, `duration_ms` isteğe bağlı. |

Kurallar:

- stdout'a **yalnızca** o JSON nesnesi yazılır. Tanılama için stderr kullanın;
  stdout'a başka bir şey karışırsa yanıt ayrıştırılamaz.
- Süreç **0** ile çıkmalıdır. Sıfır dışı çıkış, geçerli JSON bassa bile hatadır.
- stdout boşsa hata sayılır.

---

## Bölüm 3 — Adım Adım Python Eklentisi + Dinamik Ayar Formu (`settings_schema`)

Bu örnek, Ayarlar → **Eklentiler** sayfasında otomatik bir form üretir ve kullanıcının
cevaplarını `settings` üzerinden okur.

### `plugin.json`

```json
{
  "api_version": 1,
  "id": "pomodoro",
  "name": { "en": "Pomodoro", "tr": "Pomodoro" },
  "version": "0.2.0",
  "description": {
    "en": "A timer face with per-plugin settings.",
    "tr": "Kendi ayarları olan bir zamanlayıcı yüzü."
  },
  "icon": "timer",
  "entry": "run.py",
  "mode": "poll",
  "interval_secs": 30,
  "timeout_ms": 3000,
  "capabilities": ["slide", "pod", "actions"],
  "settings_schema": [
    {
      "key": "minutes",
      "label": { "en": "Session length", "tr": "Seans süresi" },
      "kind": { "kind": "number", "min": 5, "max": 120 },
      "default": 25
    },
    {
      "key": "mode",
      "label": { "en": "Mode", "tr": "Mod" },
      "kind": { "kind": "select", "options": ["work", "break"] },
      "default": "work"
    },
    {
      "key": "alert",
      "label": { "en": "Alert", "tr": "Uyarı" },
      "kind": { "kind": "bool" },
      "default": true
    },
    {
      "key": "note",
      "label": { "en": "Label", "tr": "Etiket" },
      "kind": { "kind": "text" },
      "default": "Odak"
    }
  ]
}
```

### `run.py`

```python
#!/usr/bin/env python3
"""pomodoro — `poll` modunda çalışan bir Venu eklentisi."""

import json
import sys

# Venu `settings` içine yalnızca kullanıcının kaydettiklerini koyar; varsayılanları
# eklenti uygular. Manifestteki `default` değerleriyle aynı tutun.
DEFAULTS = {"minutes": 25, "mode": "work", "alert": True, "note": "Odak"}


def read_request() -> dict:
    raw = sys.stdin.read().strip()
    if not raw:
        return {}
    try:
        data = json.loads(raw)
    except json.JSONDecodeError:
        return {}
    return data if isinstance(data, dict) else {}


def settings_of(request: dict) -> dict:
    saved = request.get("settings")
    saved = saved if isinstance(saved, dict) else {}
    merged = dict(DEFAULTS)
    for key in DEFAULTS:
        if key in saved:
            merged[key] = saved[key]
    return merged


def build_response(request: dict) -> dict:
    cfg = settings_of(request)
    minutes = cfg["minutes"] if isinstance(cfg["minutes"], (int, float)) else 25
    mode = cfg["mode"] if cfg["mode"] in ("work", "break") else "work"
    note = str(cfg["note"])

    event = request.get("event")
    action = request.get("action_id")
    if event == "action" and action == "start":
        note = f"{int(minutes)} dakikalık {mode} başladı."
    elif event == "action" and action == "refresh":
        note = "Elle yenilendi."

    return {
        "api_version": 1,
        "status": "ok",
        "pill": {
            "title": "Pomodoro",
            "subtitle": f"{mode} · {int(minutes)} dk",
            "icon": "timer",
            "badge": str(int(minutes)),
        },
        "pod": {
            "label": f"{int(minutes)} dk {mode}",
            "icon": "timer",
            "progress": 0.0,
            "active": False,
        },
        "panel": [
            {"type": "heading", "text": "Pomodoro"},
            {
                "type": "row",
                "gap": 12,
                "children": [
                    {"type": "metric", "label": "Süre", "value": str(int(minutes)), "unit": "dk"},
                    {"type": "metric", "label": "Mod", "value": mode},
                ],
            },
            {
                "type": "badge",
                "text": "Uyarı açık" if cfg["alert"] else "Sessiz",
                "tone": "accent" if cfg["alert"] else "neutral",
            },
            {"type": "text", "text": note, "muted": True},
            {"type": "divider"},
            {
                "type": "row",
                "gap": 8,
                "children": [
                    {"type": "button", "id": "start", "label": "Başlat",
                     "icon": "play", "style": "accent"},
                    {"type": "button", "id": "refresh", "label": "Yenile",
                     "icon": "refresh"},
                ],
            },
        ],
    }


def main() -> int:
    json.dump(build_response(read_request()), sys.stdout, ensure_ascii=False)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

```bash
chmod +x ~/.config/venu/plugins/pomodoro/run.py
echo '{"api_version":1,"event":"render"}' | ~/.config/venu/plugins/pomodoro/run.py
echo '{"api_version":1,"event":"action","action_id":"start","settings":{"minutes":50}}' \
  | ~/.config/venu/plugins/pomodoro/run.py
```

### `settings_schema` alanları

| Alan | Zorunlu | Not |
|---|---|---|
| `key` | evet | `settings` nesnesindeki anahtar. |
| `label` | evet | Düz string veya `{"en": "...", "tr": "..."}`. |
| `kind` | evet | `{"kind": "..."}` etiketli nesne; aşağıdaki dört tür. |
| `default` | hayır | Form ilk açıldığında gösterilen değer. |

| `kind` | JSON | Ayarlar → Eklentiler'de ne olur |
|---|---|---|
| `text` | `{"kind":"text"}` | Tek satır metin kutusu. |
| `bool` | `{"kind":"bool"}` | Açma/kapama anahtarı (`true` / `false`). |
| `number` | `{"kind":"number","min":5,"max":120}` | Sürüklenerek veya yazılarak değiştirilen sayı alanı. `min`/`max` isteğe bağlıdır; verilirse değer aralığa sıkıştırılır. |
| `select` | `{"kind":"select","options":["work","break"]}` | Açılır liste; `options` zorunlu. |

Formun çalışma biçimi:

- Eklenti satırına tıklayınca altında **Ayarlar** kartı açılır; satırlar
  `settings_schema` sırasıyla çizilir.
- Cevap yoksa manifestteki `default` gösterilir. Cevap varsa o kazanır.
- Kaydedilen değerler `~/.config/venu/config.json` içinde
  `plugins.settings.<id>.<key>` altında durur — eklenti klasöründe değil, yani
  eklentiyi silmek kullanıcının cevaplarını götürmez.
- **Varsayılanlara Sıfırla** yalnızca o eklentinin kayıtlı cevaplarını siler.
- Değişiklikler çalışan Venu'ya anında iletilir; bir sonraki istek yeni
  `settings` ile gider.

### `event == "action"` — tıklamayı işleme

Paneldeki her `button` ve `action_id` taşıyan `list_item`, tıklandığında aynı
betiği `event: "action"` ile yeniden çalıştırır. Yanıt, panelin yeni hâlidir:
tıklama sonrası ekran güncellenir, ayrı bir "cevap kanalı" yoktur.

```python
event = request.get("event")
action = request.get("action_id")
if event == "action" and action == "start":
    ...  # durumu değiştir, yeni paneli döndür
```

Hata kartındaki **Yeniden dene** de bir aksiyondur: Venu eklentiye
`action_id: "refresh"` gönderir. `refresh`'i tanımak zorunlu değildir; tanımazsanız
betik yine çalışır ve normal `render` çıktısını üretir.

### `toast` döndürme

Yanıtın `toast` alanı şu şekildedir:

```json
{
  "api_version": 1,
  "toast": { "title": "Süre doldu", "body": "5 dakika ara", "icon": "bell", "duration_ms": 4000 }
}
```

`title` ve `body` zorunlu; `icon` bir ikon adı (bugün bildirim satırında
kullanılmıyor); `duration_ms` verilmezse Venu'nun bildirim süresi kullanılır,
verilirse 1–30 saniye aralığına sıkıştırılır.

Bugünkü davranış: toast **push yoluyla gelen** yanıtlarda gösterilir (Bölüm 4).
`poll`/`action` yanıtındaki `toast` ayrıştırılır ama ekrana toast olarak düşmez.
Bir aksiyondan sonra toast istiyorsanız, aynı yanıtı Unix soketine de gönderin:

```python
import json, os, subprocess

sock = os.path.join(os.environ.get("XDG_RUNTIME_DIR", ""), "venu-agent.sock")
plugin_id = os.environ.get("VENU_PLUGIN_ID", "pomodoro")

payload = build_response(request)          # aynı yanıt
payload["toast"] = {"title": "Süre doldu", "body": "5 dakika ara"}

subprocess.run(
    ["curl", "-s", "--unix-socket", sock, "-X", "POST",
     f"http://localhost/plugin/{plugin_id}",
     "-H", "Content-Type: application/json",
     "-d", json.dumps(payload, ensure_ascii=False)],
    check=False,
)
```

---

## Bölüm 4 — Push Modu ile Anlık Veri Gönderme

`mode: "push"` manifestinde Venu eklentiyi **zamanlamaz**. Veriyi eklentinin kendisi
üretir ve aynı `PluginResponse` JSON'unu HTTP POST ile gönderir.

```json
{
  "api_version": 1,
  "id": "sicaklik",
  "name": { "en": "Temperature", "tr": "Sıcaklık" },
  "version": "0.1.0",
  "icon": "sparkle",
  "entry": "run.sh",
  "mode": "push",
  "capabilities": ["slide", "toast"]
}
```

`entry` push modunda da zorunludur ve keşif onu doğrular (klasör içinde, normal
dosya). Venu bu dosyayı hiç çalıştırmaz; boş bir yer tutucu yeterlidir.

### Unix soketi (token gerekmez)

`$XDG_RUNTIME_DIR/venu-agent.sock`, sahibine özel (`0600`). Kimlik doğrulaması
istenmez:

```bash
curl --unix-socket "$XDG_RUNTIME_DIR/venu-agent.sock" \
     -X POST http://localhost/plugin/sicaklik \
     -H 'Content-Type: application/json' \
     -d '{"api_version":1,"status":"ok","pill":{"title":"Sıcaklık","badge":"21°","icon":"sparkle"}}'
```

### TCP `127.0.0.1:18923` (token zorunlu)

Token `$XDG_RUNTIME_DIR/venu-webhook.token` dosyasındadır. İki başlık da kabul
edilir: `Authorization: Bearer …` veya `X-Venu-Token: …`.

```bash
curl -X POST http://127.0.0.1:18923/plugin/sicaklik \
     -H "Authorization: Bearer $(cat "$XDG_RUNTIME_DIR/venu-webhook.token")" \
     -H 'Content-Type: application/json' \
     -d '{"api_version":1,"status":"ok","pill":{"title":"Sıcaklık","badge":"21°"}}'
```

```bash
curl -X POST http://127.0.0.1:18923/plugin/sicaklik \
     -H "X-Venu-Token: $(cat "$XDG_RUNTIME_DIR/venu-webhook.token")" \
     -H 'Content-Type: application/json' \
     -d '{"api_version":1,"status":"ok","pill":{"title":"Sıcaklık","badge":"21°"}}'
```

Port `notifications.webhook_port` ile değiştirilebilir (varsayılan `18923`). Token
yoksa `401 Unauthorized` döner.

### Yanıt ve kurallar

Başarılı gönderim `{"status":"ok","delivered":true}` döndürür. Gövde tam bir
`PluginResponse` olmalıdır; geçersiz gövde veya geçersiz id `400 Bad Request`
verir. Yol `POST /plugin/<id>` biçimindedir ve `<id>` manifest ile aynı
`[a-z0-9_-]{1,48}` kuralından geçer.

- Push, `poll` eklentileri için de çalışır; mod yalnızca Venu'nun betiği kendi
  başına çalıştırıp çalıştırmayacağını belirler.
- Yalnızca keşfedilmiş bir id çentiğe işlenir: kayıtlı olmayan bir id'ye gelen
  push saklanmaz (pill/pod/panel görünmez).
- Push yanıtındaki `toast`, normal bildirim hattına düşer — toast'ın gerçekten
  göründüğü tek yol budur.

Kendi kendine güncelleyen küçük bir gönderici:

```sh
#!/bin/sh
# 30 saniyede bir sıcaklık gönderir.
id=sicaklik
sock="$XDG_RUNTIME_DIR/venu-agent.sock"

while :; do
  value=$(cat /sys/class/thermal/thermal_zone0/temp 2>/dev/null || echo 0)
  celsius=$((value / 1000))
  curl -s --unix-socket "$sock" -X POST "http://localhost/plugin/$id" \
       -H 'Content-Type: application/json' \
       -d "{\"api_version\":1,\"status\":\"ok\",\"pill\":{\"title\":\"Sıcaklık\",\"badge\":\"${celsius}°\"}}" \
       >/dev/null
  sleep 30
done
```

Bunu bir systemd user timer'ına ya da kendi uygulamanızın döngüsüne bağlayın;
Venu'yu hiç meşgul etmez.

> `daemon` modu manifestte tanımlıdır ama mevcut Linux arka ucu uzun ömürlü süreç
> yönetimini uygulamıyor. Bugün çalışan iki yol `poll` ve `push`.

---

## Bölüm 5 — Deklaratif Widget Kataloğu & İkonlar

Panel, `row` ve `column` ile iç içe geçen düğümlerden oluşur. Bir yaprak düğüm
kendini çizer, kardeşlerinin yerini hesaplamaz; yerleşim Venu'nun elinde kalır.

| `type` | Zorunlu | İsteğe bağlı | Örnek |
|---|---|---|---|
| `heading` | `text` | — | `{"type":"heading","text":"Bugün"}` |
| `text` | `text` | `muted` (varsayılan `false`) | `{"type":"text","text":"Açık","muted":true}` |
| `metric` | `label`, `value` | `unit` | `{"type":"metric","label":"Nem","value":"38","unit":"%"}` |
| `progress` | `label`, `fraction` | — | `{"type":"progress","label":"Kota","fraction":0.42}` |
| `row` | `children` | `gap` | `{"type":"row","gap":12,"children":[…]}` |
| `column` | `children` | `gap` | `{"type":"column","gap":6,"children":[…]}` |
| `button` | `id`, `label` | `icon`, `style` | `{"type":"button","id":"go","label":"Git","icon":"power","style":"accent"}` |
| `list_item` | `title` | `subtitle`, `trailing`, `action_id` | `{"type":"list_item","title":"İstanbul","subtitle":"Parçalı bulutlu","trailing":"21°","action_id":"open-istanbul"}` |
| `badge` | `text` | `tone` | `{"type":"badge","text":"Yeni","tone":"success"}` |
| `divider` | — | — | `{"type":"divider"}` |

- `fraction` çizilirken `0..=1` aralığına sıkıştırılır.
- `gap` varsayılan olarak `row` için 8, `column` için 6 pikseldir; `0..=48`
  aralığına kırpılır.
- `button` tıklandığında `event: "action"` ve `action_id` = butonun `id`'si gönderilir.
- `list_item` yalnızca `action_id` taşıyorsa tıklanabilir olur.

### `ButtonStyle`

`default`, `accent`, `danger`. Başka bir değer yanıtın ayrıştırılmasını bozar ve o
çalıştırma hata sayılır.

```json
{"type":"button","id":"sil","label":"Sil","icon":"trash","style":"danger"}
```

### `BadgeTone`

`neutral`, `accent`, `success`, `warning`, `danger`.

```json
{"type":"badge","text":"Uyarı","tone":"warning"}
```

### Birleşik örnek

```json
{
  "panel": [
    { "type": "heading", "text": "Hava durumu" },
    { "type": "row", "gap": 12, "children": [
      { "type": "metric", "label": "Hissedilen", "value": "23", "unit": "°C" },
      { "type": "metric", "label": "Nem", "value": "68", "unit": "%" }
    ] },
    { "type": "progress", "label": "Yağış olasılığı", "fraction": 0.25 },
    { "type": "badge", "text": "Parçalı bulutlu", "tone": "neutral" },
    { "type": "text", "text": "Demo verisi.", "muted": true },
    { "type": "divider" },
    { "type": "list_item", "title": "Yarın", "subtitle": "Açık", "trailing": "24°" },
    { "type": "row", "gap": 8, "children": [
      { "type": "button", "id": "refresh", "label": "Yenile", "icon": "refresh", "style": "accent" },
      { "type": "button", "id": "open", "label": "Ayrıntı", "icon": "open-external" }
    ] }
  ]
}
```

### İkonlar

`icon` alanları Venu'nun yerleşik ikon adlarından birini alır. Yerleşik liste
(`crates/venu-core/src/notch/icons.rs`):

```
mic-on  mic-off  sound-on  sound-off  moon  keep-awake
settings  pin  unpin  pointer  chevron-left  chevron-right  close
power  open-external  copy  link  folder  file  trash  add  clipboard
prev-track  next-track  play  pause  music-note  refresh  bell
clock  calendar  timer  stats  sparkle  check
```

Kurallar:

- Adlar küçük harf kebab-case'tir; `snake_case` (`mic_on`), büyük harf ve baştaki
  sondaki boşluklar da aynı ikona çözülür.
- Bilinmeyen bir ad hata vermez, sadece hiçbir şey çizilmez — manifest bozulmaz.
- `pill`, `pod` ve `button` ikonları çizilir; `toast.icon` bugün kullanılmıyor.

### Yetenek (capability) kapıları

| Yetenek | Etkisi |
|---|---|
| `slide` | Eklenti karusele girebilir; `pill` döndürmesi gerekir. |
| `pod` | Çentik yanında uydu pod çizebilir; `pod` döndürmesi gerekir. |
| `actions` | Bildirimsel; buton/liste tıklamaları bugün bu bayrak olmadan da çalışır. |
| `toast` | Bildirimsel; toast'ı push yanıtları gösterir. |

`slide` veya `pod` yoksa ilgili yüz hiç çizilmez; bunlar kodda zorunlu olarak
denetlenir.

---

## Bölüm 6 — Güvenlik Sınırları, Hata Yönetimi ve İpuçları

Venu eklenti çıktısını güvenilmeyen girdi sayar.

### `PluginId` kuralları

`[a-z0-9_-]{1,48}` — küçük harf, rakam, tire ve alt çizgi. Nokta, eğik çizgi,
boşluk ve büyük harf reddedilir. Aynı kural `POST /plugin/<id>` yolundaki id için
de geçerlidir, yani id hiçbir zaman klasör dışına çıkamaz. `id` klasör adıyla
eşleşmelidir.

### `entry` doğrulaması

- Göreli olmalı; `/` veya `\` ile başlayan mutlak yol reddedilir.
- `..` ve boş parça içeren yol reddedilir (`a/../b`, `../evil.sh`).
- Keşifte hem eklenti klasörü hem giriş dosyası `canonicalize` edilir; giriş
  dosyası klasörün **içinde** ve **normal dosya** olmak zorundadır. Klasör dışına
  işaret eden bir sembolik bağ da reddedilir. Yani manifest Venu'yu `/usr/bin/curl`
  gibi bir yere yönlendiremez.

### Ortam değişkenleri ve çalışma dizini

Venu çocuk süreci `env_clear()` ile başlatır. Süreç yalnızca şunları görür:

| Değişken | Değer |
|---|---|
| `PATH` | Venu'nun `PATH`'i; yoksa `/usr/local/bin:/usr/bin:/bin` |
| `HOME` | Venu'nun ortamından (boşsa atlanır) |
| `XDG_CONFIG_HOME` | Venu'nun ortamından (boşsa atlanır) |
| `XDG_RUNTIME_DIR` | Venu'nun ortamından (boşsa atlanır) |
| `VENU_PLUGIN_ID` | Manifestteki id |
| `VENU_PLUGIN_DIR` | Eklenti klasörünün tam yolu |
| `VENU_LANG` | `en` veya `tr` |

Çalışma dizini eklenti klasörüdür; yan dosyaları göreli yolla okuyabilirsiniz.
`API_KEY`, `SSH_AUTH_SOCK`, `DBUS_SESSION_BUS_ADDRESS` gibi değişkenler **yoktur**.

### Zaman ve çıktı sınırları

| Sınır | Değer |
|---|---|
| `timeout_ms` | `500..=10000`, varsayılan `3000`. Süre dolunca süreç öldürülür. |
| `interval_secs` | `1..=86400`, varsayılan `60`. |
| stdout | En fazla **256 KiB**. Aşarsa hata. |
| stderr | En fazla **8 KiB**. Mesajın yalnızca ilk 200 karakteri hata satırına eklenir. |

### Hata yönetimi

- Sıfır dışı çıkış kodu, boş stdout, UTF-8 olmayan çıktı ve ayrıştırılamayan JSON
  birer hatadır. JSON geçerli olsa bile sıfır dışı çıkış yanıt sayılmaz.
- Art arda hatalarda bekleme süresi üstel geri çekilir: **5 s → 15 s → 60 s →
  300 s** (sonra 300 s'de kalır). Bu sırada son iyi yanıt saklanır; pill ve pod
  ondan çizilmeye devam eder, panelde hata kartı görünür.
- Bekleme süresi dolmadan eklenti çalıştırılmaz; başarılı bir yanıt sayacı ve
  beklemeyi sıfırlar.
- Oturum kilitliyken (`PluginHost::set_paused`) tüm yoklama durur, kilit açılınca
  kaldığı yerden devam eder.
- Tüm eklentiler tek bir işçi iş parçacığında sırayla çalışır: aynı eklentinin iki
  çalışması üst üste binmez, ama yavaş bir eklenti diğerlerini de geciktirir.

### Hata kartı

Panelde hata kartı şunları gösterir:

- **Hata** etiketi ve birden fazla hatada `×N` sayacı.
- Hata mesajı: süreç hatası varsa o (çıkış kodu, timeout, bozuk JSON), yoksa
  yanıttaki `status.error` metni.
- **Yeniden dene** — eklentiyi hemen çalıştırır. Venu bu düğmeyi eklentiye
  `action_id: "refresh"` olarak iletir.
- **Devre dışı** — id'yi `plugins.disabled_ids` içine yazar, config'i kaydeder ve
  eklentiyi anında durdurur. `venu --plugins enable <id>` ile geri açılır.

### İpuçları

1. **Varsayılanları eklenti uygular.** `settings` boş gelebilir; Venu manifestteki
   `default` değerlerini isteğe enjekte etmez.
2. **Hatada pill göndermeye devam edin.** `status: {"error": …}` döndürürken `pill`
   alanını da ekleyin; aksi hâlde eklenti karuselden düşer ve hata kartı
   görünmez.
3. **stdout tek bir JSON olsun.** `set -x`, `echo` ile ilerleme yazımı veya uyarı
   çıktıları stderr'e gitsin.
4. **Ağı `timeout_ms` içinde tutun.** 3 saniyelik varsayılan ağ için dardır;
   `timeout_ms` yükseltin veya veriyi önbelleğe alın. Uzun süren işler için push
   moduna geçin.
5. **`VENU_LANG` ile dil seçin.** Manifestte `{"en": …, "tr": …}` verip panellerde
   `request["lang"]`'a bakmak iki dilde de doğru metin verir.
6. **Hermetik davranın.** Örnekler gibi deterministik veri üretmek, eklentiyi
   test etmeyi ve hata ayıklamayı kolaylaştırır.

### Hata ayıklama sırası

```bash
# 1) Elle besleyin: sorun betikte mi, Venu'da mı?
echo '{"api_version":1,"event":"render"}' | ~/.config/venu/plugins/<id>/run.sh

# 2) Keşif ne diyor? STATE "disabled" ise açın.
venu --plugins list

# 3) Manifest reddi / çalıştırma hatası satırları:
journalctl --user -u venu -f

# 4) Yeniden tarayın.
venu --plugins reload
```

Sık görülenler:

| Belirti | Olası neden |
|---|---|
| Eklenti listede yok | `plugin.json` yok, manifest geçersiz, ya da `entry` klasör dışına çıkıyor / eksik (`journalctl`'de tek satır). |
| Listede var, çentikte yok | `capabilities` içinde `slide` yok, `pill` döndürülmüyor ya da hiç başarılı yanıt gelmedi. |
| Panel boş | `panel` boş dizi ya da düğüm `type` değeri yazım hatası (`chart` gibi bilinmeyen tür reddedilir). |
| Hata kartı, mesaj "timed out" | `timeout_ms` çok küçük; artırın. |
| Hata kartı, mesaj "Permission denied" | `entry` çalıştırılabilir değil; `chmod +x` uygulayın. |
| Hata kartı, mesaj "invalid JSON" | stdout'a JSON dışında bir şey yazıldı. |
