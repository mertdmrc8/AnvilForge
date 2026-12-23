# Anvil Forge v1.0.0

**AnvilGrid**, **AnvilWrite** ve gelecekteki **AnvilPress** uygulamalarını tek merkezden başlatan, kuran, güncelleyen ve temalarını eşitleyen saf Native Rust (`eframe`/`egui`/`glow`) başlatıcı ve paket yöneticisi.

## Öne Çıkan Özellikler
- **Tek Merkezden Uygulama Yönetimi:** Kurulu `AnvilGrid` ve `AnvilWrite` sürümlerini Windows Kayıt Defteri ve kurulum klasörlerinden otomatik algılar; eksik olanı kurar, eski sürümleri GitHub Releases'tan kota sınırı olmadan (`releases/latest`) tek tıkla günceller (**Kur / Güncelle / Tümünü Güncelle**).
- **Birleşik Çerçevesiz Fluent Arayüz:** `AnvilGrid` ve `AnvilWrite` ile birebir uyumlu 36px birleşik üst başlık çubuğu (`− □ ×`), 8 yönlü yeniden boyutlandırma, Windows 11 yuvarlatılmış köşeler ve 5 ortak tema (`Koyu`, `Koyu Gri`, `Renkli`, `Beyaz`, `Gece Mavisi`).
- **Otomatik Tema Eşitleme:** Anvil Forge'da seçtiğiniz tema, açık olduğunda `AnvilGrid` ve `AnvilWrite` ayarlarına mevcut kullanıcı tercihlerini koruyarak otomatik yansıtılır.
- **Birleşik Son Dosyalar & Akıllı Sürükle-Bırak:** Her iki uygulamanın son kullanılan dosyalarını tek listede birleştirir (arama, uygulamaya göre filtreleme, sabitleme, klasörde göster). Pencereye `.xlsx`/`.csv`/`.ods` bırakınca `AnvilGrid`'de, `.docx`/`.awdoc`/`.rtf`/`.md`/`.txt` bırakınca `AnvilWrite`'ta doğrudan açılır.
- **Hızlı Komut Paleti (`Ctrl+K`) & Kısayollar:** Klavyeyle anında uygulama/dosya açma, yeni belge/tablo başlatma, tema değiştirme ve güncelleme denetimi (`F5`, `Ctrl+,`, `Esc`).
- **Kurulum & Otomatik Güncelleme:** Inno Setup 6 Türkçe kurulum (`C:\Program Files\AnvilForge`) + Anvil Forge'un kendi otomatik güncelleyicisi.

## Derleme ve Test
```powershell
cargo test
cargo build --release
```
