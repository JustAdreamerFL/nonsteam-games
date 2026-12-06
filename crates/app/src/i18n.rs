use nonsteam_core::config;
use std::collections::HashMap;
use std::sync::LazyLock;

static LANGUAGE: LazyLock<String> = LazyLock::new(resolve_language);

fn resolve_language() -> String {
    for var in ["NONSTEAM_LANG", "SAC_LANG"] {
        if let Ok(value) = std::env::var(var) {
            if let Some(code) = normalize(&value) {
                return code;
            }
        }
    }
    if let Some(value) = config::read_text("language") {
        if let Some(code) = normalize(&value) {
            return code;
        }
    }
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(var) {
            if let Some(code) = normalize(&value) {
                return code;
            }
        }
    }
    "en".to_string()
}

fn normalize(raw: &str) -> Option<String> {
    let token = raw.split(':').next().unwrap_or(raw);
    let token = token.split('.').next().unwrap_or(token);
    let token = token.replace('-', "_");
    let code = token.split('_').next().unwrap_or(&token).to_lowercase();
    (code.len() >= 2 && code.len() <= 3 && code.chars().all(|ch| ch.is_ascii_alphabetic()))
        .then_some(code)
}

pub fn language() -> &'static str {
    LANGUAGE.as_str()
}

pub fn is_sk() -> bool {
    language() == "sk"
}

/// English is the source language. The Slovak dictionary covers the complete
/// user-visible surface; unknown strings fall through unchanged.
pub fn tr(key: &str) -> String {
    if !is_sk() {
        return key.to_string();
    }
    static SK: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for (en, sk) in [
            ("nonsteam games", "nonsteam hry"),
            ("Add Game", "Pridať hru"),
            ("Add Game…", "Pridať hru…"),
            ("Preferences", "Nastavenia"),
            ("Keyboard Shortcuts", "Klávesové skratky"),
            ("About nonsteam games", "O aplikácii nonsteam games"),
            ("Quit", "Ukončiť"),
            ("Configured", "Nastavený"),
            ("Not configured", "Nenastavený"),
            (
                "SteamGridDB provides better artwork for non-Steam shortcuts.",
                "SteamGridDB poskytuje lepšie obrázky pre non-Steam odkazy.",
            ),
            ("Keyboard Shortcuts…", "Klávesové skratky…"),
            ("Non-Steam games", "Non-Steam hry"),
            ("Add a non-Steam game", "Pridať hru, ktorá nie je zo Steamu"),
            ("Refresh library", "Obnoviť knižnicu"),
            ("Main menu", "Hlavná ponuka"),
            ("SteamGridDB API key…", "API kľúč SteamGridDB…"),
            ("API key", "API kľúč"),
            ("SteamGridDB API key", "API kľúč SteamGridDB"),
            ("Keyboard Shortcuts", "Klávesové skratky"),
            ("General", "Všeobecné"),
            ("Artwork", "Obrázky"),
            ("Previous variant", "Predchádzajúci variant"),
            ("Next variant", "Ďalší variant"),
            ("Zoom in", "Priblížiť"),
            ("Zoom out", "Oddialiť"),
            ("Reset zoom", "Obnoviť priblíženie"),
            ("Previous / next variant", "Predchádzajúci, ďalší variant"),
            ("Zoom in / out / reset", "Priblížiť, oddialiť, obnoviť"),
            ("Close dialog", "Zavrieť dialóg"),
            ("No non-Steam games", "Žiadne non-Steam hry"),
            (
                "Use the + button to add a game to your Steam library.",
                "Pomocou tlačidla + pridajte hru do knižnice Steamu.",
            ),
            ("Add Game…", "Pridať hru…"),
            ("Edit {name}", "Upraviť {name}"),
            ("Game executable", "Spustiteľný súbor hry"),
            ("Choose…", "Vybrať…"),
            (
                "Choose the game executable first.",
                "Najprv vyberte spustiteľný súbor hry.",
            ),
            ("Game name", "Názov hry"),
            ("Search Steam", "Hľadať na Steame"),
            ("Searching Steam...", "Hľadám na Steame..."),
            (
                "No Steam match. Generated artwork will be used.",
                "Zhoda na Steame sa nenašla. Použije sa vygenerovaný obrázok.",
            ),
            ("Steam match", "Zhoda na Steame"),
            ("Matching game", "Zodpovedajúca hra"),
            ("Continue", "Pokračovať"),
            ("Back", "Späť"),
            ("Cancel", "Zrušiť"),
            ("Approve and install", "Potvrdiť a nainštalovať"),
            ("Create Shortcut", "Vytvoriť odkaz"),
            ("Steam app ID", "Steam app ID"),
            ("Use", "Použiť"),
            (
                "Enter a numeric Steam app ID.",
                "Zadajte číselné Steam app ID.",
            ),
            (
                "Select the matching game, then continue.",
                "Vyberte správnu hru a pokračujte.",
            ),
            ("Enter a game name first.", "Najprv zadajte názov hry."),
            ("Enter a game name.", "Zadajte názov hry."),
            (
                "Choose an executable first.",
                "Najprv vyberte spustiteľný súbor.",
            ),
            ("Search to find a match", "Hľadať zhodu"),
            (
                "These images will be used for the game in your Steam library. Click an artwork to change its variant.",
                "Tieto obrázky sa použijú pre hru v knižnici Steamu. Kliknutím na obrázok zmeníte jeho variant.",
            ),
            ("Search failed", "Hľadanie zlyhalo"),
            ("Loading artwork…", "Načítavam obrázky…"),
            ("Artwork is ready", "Obrázky sú pripravené"),
            (
                "No Steam match. Generated artwork will be used.",
                "Zhoda na Steame sa nenašla. Použije sa vygenerovaný obrázok.",
            ),
            ("Install failed", "Inštalácia zlyhala"),
            ("Save changes", "Uložiť zmeny"),
            (
                "Reset to official Steam artwork",
                "Obnoviť oficiálne obrázky zo Steamu",
            ),
            (
                "Deletes the shortcut and its artwork.",
                "Odstráni odkaz a jeho obrázky.",
            ),
            ("Artwork Variants", "Varianty obrázkov"),
            ("Installing…", "Inštalujem…"),
            ("Library card (wide)", "Karta knižnice (široká)"),
            ("Portrait capsule", "Portrétny obal"),
            ("Hero banner", "Hero banner"),
            ("Logo", "Logo"),
            ("Shortcut icon", "Ikona odkazu"),
            ("Alternate", "Alternatíva"),
            ("White logo", "Biele logo"),
            ("No logo", "Bez loga"),
            ("Material", "Materiál"),
            ("Official", "Oficiálne"),
            ("Custom", "Vlastné"),
            ("Black", "Čierne"),
            ("Steam official", "Oficiálne zo Steamu"),
            ("Change artwork", "Zmeniť obrázok"),
            ("Use this variant", "Použiť tento variant"),
            ("Open", "Otvoriť"),
            ("Choose artwork", "Vybrať obrázok"),
            ("Official", "Oficiálne"),
            ("No artwork loaded", "Obrázok sa nenačítal"),
            ("No variants available", "Žiadne varianty nie sú dostupné"),
            ("Loading artwork…", "Načítavam obrázky…"),
            ("Add to Steam", "Pridať do Steamu"),
            ("Add another", "Pridať ďalšiu"),
            ("Add another game", "Pridať ďalšiu hru"),
            ("Game details", "Podrobnosti hry"),
            ("Steam app ID", "Steam app ID"),
            ("Save changes", "Uložiť zmeny"),
            ("Artwork Variants", "Varianty obrázkov"),
            (
                "Pick a different SteamGridDB variant for each type.",
                "Vyberte iný variant SteamGridDB pre každý typ.",
            ),
            ("Change", "Zmeniť"),
            (
                "Add a key to change artwork variants.",
                "Pridajte kľúč na zmenu variantov obrázkov.",
            ),
            ("Set up", "Nastaviť"),
            ("Danger zone", "Nebezpečná zóna"),
            (
                "Reset to official Steam artwork",
                "Obnoviť oficiálne obrázky zo Steamu",
            ),
            (
                "Replaces the current artwork with Steam's official images.",
                "Nahradí aktuálne obrázky oficiálnymi obrázkami Steamu.",
            ),
            ("Reset", "Obnoviť"),
            ("Remove from Steam", "Odstrániť zo Steamu"),
            (
                "Deletes the shortcut and its artwork.",
                "Odstráni odkaz a jeho obrázky.",
            ),
            ("Remove", "Odstrániť"),
            (
                "The game name cannot be empty.",
                "Názov hry nemôže byť prázdny.",
            ),
            (
                "The Steam app ID must be a number.",
                "Steam app ID musí byť číslo.",
            ),
            ("Rename failed", "Premenovanie zlyhalo"),
            ("Remove failed", "Odstránenie zlyhalo"),
            ("Library refreshed", "Knižnica obnovená"),
            ("SteamGridDB API key saved", "API kľúč SteamGridDB uložený"),
            (
                "SteamGridDB API key is already set.",
                "API kľúč SteamGridDB je už nastavený.",
            ),
            ("Welcome to nonsteam games", "Vitajte v nonsteam hrách"),
            (
                "SteamGridDB provides better artwork. Get your API key automatically with Steam, or skip and keep plain Steam artwork.",
                "SteamGridDB poskytuje lepšie obrázky. Získajte API kľúč automaticky cez Steam, alebo pokračujte s obyčajnými obrázkami Steamu.",
            ),
            ("Get API key automatically", "Získať API kľúč automaticky"),
            (
                "Automated API key retrieval is not available on this system.",
                "Automatické získanie API kľúča nie je na tomto systéme dostupné.",
            ),
            (
                "SteamGridDB provides better artwork. Paste your API key below, or skip and keep plain Steam artwork.",
                "SteamGridDB poskytuje lepšie obrázky. Vložte svoj API kľúč nižšie, alebo pokračujte s obyčajnými obrázkami Steamu.",
            ),
            ("Paste an existing API key", "Vložte existujúci API kľúč"),
            ("Get API key manually", "Získať API kľúč manuálne"),
            ("Paste your API key first.", "Najprv vložte API kľúč."),
            ("Checking key…", "Kontrolujem kľúč…"),
            (
                "Key saved. SteamGridDB artwork is ready.",
                "Kľúč je uložený. Obrázky SteamGridDB sú pripravené.",
            ),
            (
                "That key didn't work. Check it and your connection, or skip.",
                "Tento kľúč nefunguje. Skontrolujte ho a pripojenie, alebo pokračujte bez neho.",
            ),
            ("Skip for now", "Zatiaľ preskočiť"),
            ("Save key", "Uložiť kľúč"),
            ("Artwork is ready", "Obrázky sú pripravené"),
            (
                "Installed {name}. Restart Steam to see it in your library.",
                "Nainštalované: {name}. Reštartujte Steam, aby sa hra zobrazila v knižnici.",
            ),
            ("Remove {name}?", "Odstrániť {name}?"),
            (
                "Deletes the non-Steam shortcut and its artwork. If Steam is open, restart it to see the change.",
                "Odstráni non-Steam odkaz a jeho obrázky. Ak je Steam otvorený, reštartujte ho, aby sa zmena prejavila.",
            ),
            (
                "Steam installation not found",
                "Inštalácia Steamu sa nenašla",
            ),
            (
                "No Steam user config found",
                "Nenašla sa konfigurácia používateľa Steamu",
            ),
            ("Shortcut not found", "Odkaz sa nenašiel"),
            ("Name is empty", "Názov je prázdny"),
            (
                "Refreshing official Steam artwork for {name} …",
                "Obnovujem oficiálne obrázky Steamu pre {name} …",
            ),
            (
                "Official artwork refreshed",
                "Oficiálne obrázky boli obnovené",
            ),
            ("Artwork already complete", "Obrázky už sú kompletné"),
            (
                "Generated placeholder artwork",
                "Vygenerované náhradné obrázky",
            ),
            ("Install failed", "Inštalácia zlyhala"),
            (
                "Steam is running - close it first",
                "Steam beží, najprv ho zavrite",
            ),
            ("Search failed", "Hľadanie zlyhalo"),
            ("SteamGridDB artwork", "Obrázky SteamGridDB"),
            ("Loading Steam artwork...", "Načítavam obrázky zo Steamu..."),
        ] {
            map.insert(en, sk);
        }
        map
    });
    SK.get(key).copied().unwrap_or(key).to_string()
}

pub fn tr_args(key: &str, args: &[(&str, &str)]) -> String {
    let mut text = tr(key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}
