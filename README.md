# SecondChance

Windows 11 görev çubuğu sistem tepsisinden çift monitör ekran modlarını ve ana ekranı hızlıca değiştirmek için Rust ile yazılmış hafif bir araç.

## Özellikler

- **Dinamik tepsi ikonu:** Aktif ekran modunu (`Yalnız 1. ekran`, `Yinele`, `Genişlet`, `Yalnız 2. ekran`) ve `Genişlet` modunda ana ekranın hangisi olduğunu gösterir.
- **Fare tekerleği ile mod değiştirme:** Yalnızca tepsi ikonu üzerindeyken kaydırmayı yakalar; varsayılan 350 ms gecikme (debounce) ve ekran altı önizleme göstergesiyle geçiş yapar.
- **Orta tık ile ana ekran değiştirme:** `Genişlet` modundayken ana ekranı döngüsel olarak değiştirir (`1 -> 2 -> 3 -> 1`).
- **Hızlı açılır panel (sol tık):** Windows 11 Acrylic tasarımlı, klavye ile kullanılabilir (`Yukarı/Aşağı/Tab/Enter/Space/Esc`) mod ve ana ekran seçici.
- **Geri alma koruması:** Tek ekran modlarına geçişte 10 saniye içinde onaylanmazsa veya `Esc` basılırsa önceki moda geri döner.
- **Ayarlar penceresi (Mica):**
  - Scroll döngüsündeki modları filtreleme (en az bir mod açık kalır).
  - Scroll gecikmesi (`Anında`, `200 ms`, `350 ms`, `500 ms`) ve yön tersleme.
  - Geri alma koruması ve Windows ile otomatik başlatma.
  - Tema seçimi (`Sistem`, `Koyu`, `Açık`).
  - İsteğe bağlı genel kısayollar (**varsayılanda kapalı**): `Ctrl+Alt+Sağ`, `Ctrl+Alt+Sol`, `Ctrl+Alt+M`.
- **Anlaşılır hata mesajları:** Windows ekran API'si hata kodlarını Türkçe açıklamalara çevirir.
- **Tekil uygulama koruması:** Aynı anda yalnızca bir kopya çalışır.

## Gereksinimler

- Windows 10/11 (x64)
- Derleme için: Rust (`cargo`) ve kurulum paketi için [Inno Setup 6](https://jrsoftware.org/isinfo.php)

## Derleme ve kurulum paketi

```powershell
cargo build --release
iscc installer\SecondChance.iss
```

Derleme çıktıları:

- `target\release\SecondChance.exe`
- `dist\SecondChance-Setup-1.0.0.exe`

GitHub Actions (`.github/workflows/build.yml`) her `push` ve `pull_request` işleminde release binary ve Inno Setup kurulum paketini otomatik derler. `v*` etiketi (ör. `v1.0.0`) gönderildiğinde GitHub Release oluşturup iki dosyayı da ekler.

## Ayarlar dosyası

Kullanıcı ayarları `%APPDATA%\SecondChance\config.json` konumunda saklanır.

## Lisans

MIT
