//! MC-2: find a verification code in a mail's subject, then its body. Pure functions, no I/O.
//!
//! A code is 4–8 chars: digits (also `123 456` / `123-456`), or letters + digits with at least one
//! digit. It must sit near an explicit code marker ("code", "OTP", "passcode"...); generic words like
//! "sign-in" or "login" never qualify on their own; markers are whole words ("PIN1234" holds none).
//! Lowercase codes count only right after a marker and ":" or "is"/"est" ("your code: a7k2p9"). The
//! closest candidate wins. Everything else that looks like a number (dates, times, prices,
//! phone/order/account numbers, URLs, colors, long ids) is rejected.
//! Work is linear in the text: keyword hits are capped and every per-candidate scan is bounded.

/// Lowercase, EN/FR. A token is a candidate only near one of these.
const KEYWORDS: &[&str] = &["code", "codes", "verification", "vérification", "otp", "passcode", "pin", "one-time password"];
/// Within 30 chars of a keyword, these mean it isn't a login code (zip code, promo code, QR code...).
const NOT_A_LOGIN: &[&str] = &[
    "postal", "zip", "promo", "discount", "coupon", "réduction", "reduction", "voucher", "qr", "source", "dress",
    "country", "gift", "cadeau", "referral", "parrainage", "tracking", "suivi", "%", "off", "sale", "soldes",
    "offer", "offre", "checkout", "panier",
];
/// Within 20 chars before a token, these mean it's another kind of number.
const OTHER_NUMBER: &[&str] = &[
    "order", "commande", "invoice", "facture", "n°", "nº", "no.", "tel", "tél", "phone", "call", "appel", "ref", "réf",
    "card", "carte", "ending", "terminant", "total", "amount", "montant", "price", "prix", "ticket", "iban", "colis",
    "parcel", "tracking", "suivi",
];
/// Max chars between a keyword and a code.
const BODY_GAP: usize = 80;
const SUBJECT_GAP: usize = 40;
/// A 19xx/20xx token is only taken right next to a keyword ("code: 2024"), otherwise it's a year.
const YEAR_GAP: usize = 15;
/// Right before a token (after optional "number"/"no."/"#"...), these label it as another number.
const LABELED: &[&str] = &["account", "acct", "compte", "customer", "client", "order", "invoice", "ref", "reference"];
/// The same for a device, session or version number, but these nouns also just end a phrase that introduces the code
/// ("code for your new device: 845921", or the code on its own line): see `labeled`.
const LABELED_THING: &[&str] = &["device", "appareil", "session", "version"];
const LABEL_FILLER: &[&str] = &["number", "no.", "no", "n°", "nº", "numéro", "num", "id", "#", ":"];
/// Keyword hits kept (earliest first): bounds the work on hostile 256 KiB bodies.
const MAX_HITS: usize = 200;
/// A space-delimited word longer than this is not a code's surrounding (ids, URLs, junk).
const WORD_MAX: usize = 64;

pub fn extract(subject: &str, body: &str) -> Option<String> {
    find(subject, SUBJECT_GAP).or_else(|| find(body, BODY_GAP))
}

struct Tok {
    start: usize,
    end: usize,
    code: String,
}

fn find(text: &str, max_gap: usize) -> Option<String> {
    let (c, breaks) = normalize(text);
    // Char-for-char lowercase, so indexes match `c`.
    let l: Vec<char> = c.iter().map(|ch| ch.to_lowercase().next().unwrap_or(*ch)).collect();
    let kws = keyword_spans(&l); // sorted by start, non-overlapping
    candidates(&c)
        .into_iter()
        .filter_map(|t| {
            let i = kws.partition_point(|&(ks, _)| ks < t.end);
            let before = i.checked_sub(1).map(|j| kws[j].1).filter(|&ke| ke <= t.start).map(|ke| t.start - ke);
            let after = kws.get(i).map(|&(ks, _)| ks - t.end);
            let (gap, limit) = if t.code.bytes().any(|b| b.is_ascii_lowercase()) {
                // Only "marker: code" / "marker is|est code" ("code by a7k2p9" is not one).
                let gap = before?;
                let marked = gap <= 5 && matches!(l[t.start - gap..t.start].iter().collect::<String>().trim(), ":" | "is" | "est");
                (gap, if marked { max_gap } else { 0 })
            } else {
                let year = t.code.len() == 4 && (t.code.starts_with("19") || t.code.starts_with("20")) && t.code.bytes().all(|b| b.is_ascii_digit());
                (before.into_iter().chain(after).min()?, if year { max_gap.min(YEAR_GAP) } else { max_gap })
            };
            (gap <= limit).then_some((gap, t))
        })
        .filter(|(_, t)| plausible(&c, &l, &breaks, t))
        .min_by_key(|(gap, t)| (*gap, t.start))
        .map(|(_, t)| t.code)
}

/// Whitespace runs -> one space; zero-width chars (mail preheaders) dropped. Also the positions (ascending) of the
/// spaces that stand for a line break.
fn normalize(s: &str) -> (Vec<char>, Vec<usize>) {
    let mut v: Vec<char> = Vec::with_capacity(s.len());
    let mut breaks = vec![];
    for ch in s.chars() {
        if matches!(ch, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{00ad}' | '\u{034f}') {
            continue;
        }
        if !ch.is_whitespace() {
            v.push(ch);
        } else if v.last().is_some_and(|&p| p != ' ') {
            v.push(' ');
        }
        if ch == '\n' && v.last() == Some(&' ') && breaks.last() != Some(&(v.len() - 1)) {
            breaks.push(v.len() - 1);
        }
    }
    (v, breaks)
}

/// Positions in `hay[from..to]` where `w` occurs as a whole word (boundaries only checked on alphanumeric
/// ends): "pin" is not in "pin1234", "code" not in "barcode".
fn word_at<'a>(hay: &'a [char], from: usize, to: usize, w: &'a [char]) -> impl Iterator<Item = usize> + 'a {
    let n = w.len();
    (from..to.saturating_sub(n.saturating_sub(1))).filter(move |&i| {
        i + n <= to
            && hay[i..i + n] == *w
            && (!w[0].is_alphanumeric() || i == 0 || !hay[i - 1].is_alphanumeric())
            && (!w[n - 1].is_alphanumeric() || i + n == hay.len() || !hay[i + n].is_alphanumeric())
    })
}

fn has_word(hay: &[char], from: usize, to: usize, w: &str) -> bool {
    let w: Vec<char> = w.chars().collect();
    let found = word_at(hay, from, to, &w).next().is_some();
    found
}

fn keyword_spans(l: &[char]) -> Vec<(usize, usize)> {
    let mut v = vec![];
    for k in KEYWORDS {
        let k: Vec<char> = k.chars().collect();
        v.extend(word_at(l, 0, l.len(), &k).take(MAX_HITS).map(|s| (s, s + k.len())));
    }
    v.sort_unstable();
    v.truncate(MAX_HITS);
    v.retain(|&(s, e)| {
        let (a, b) = (s.saturating_sub(30), (e + 30).min(l.len()));
        !NOT_A_LOGIN.iter().any(|w| has_word(l, a, b, w))
    });
    v
}

fn candidates(c: &[char]) -> Vec<Tok> {
    let run_end = |i: usize| (i..c.len()).find(|&j| !c[j].is_ascii_alphanumeric()).unwrap_or(c.len());
    let digits = |a: usize, b: usize| c[a..b].iter().all(char::is_ascii_digit);
    let (mut out, mut i) = (vec![], 0);
    while i < c.len() {
        if !c[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let (s, e) = (i, run_end(i));
        i = e;
        // Glued to a non-ASCII letter (e.g. "é1234"): part of a word.
        if (s > 0 && c[s - 1].is_alphanumeric()) || (e < c.len() && c[e].is_alphanumeric()) {
            continue;
        }
        // "123 456" / "123-456": two groups of 3–4 digits, returned without the separator.
        if digits(s, e) && (3..=4).contains(&(e - s)) && e + 1 < c.len() && matches!(c[e], ' ' | '-') {
            let e2 = run_end(e + 1);
            if (3..=4).contains(&(e2 - e - 1)) && digits(e + 1, e2) && !(e2 < c.len() && c[e2].is_alphanumeric()) {
                out.push(Tok { start: s, end: e2, code: c[s..e].iter().chain(&c[e + 1..e2]).collect() });
                i = e2;
                continue;
            }
        }
        // Lowercase ones are only accepted right after a marker (see `find`).
        if (4..=8).contains(&(e - s)) && c[s..e].iter().any(char::is_ascii_digit) {
            out.push(Tok { start: s, end: e, code: c[s..e].iter().collect() });
        }
    }
    out
}

fn plausible(c: &[char], l: &[char], breaks: &[usize], t: &Tok) -> bool {
    let (s, e) = (t.start, t.end);
    let before = |k: usize| if s >= k { c[s - k] } else { ' ' };
    let at = |i: usize| c.get(i).copied().unwrap_or(' ');
    // Part of a longer number: 1-800-555-0199, 12.50, 14:30, 06/12/2026, "0800 123 4567", IBAN groups.
    const SEP: &str = " -.,:/";
    if (SEP.contains(before(1)) && before(2).is_ascii_digit()) || (SEP.contains(at(e)) && at(e + 1).is_ascii_digit()) {
        return false;
    }
    // Symbol right before/after (one space allowed): #order, $/€ prices, +33 phone, © 2026, (555) 123-4567, 20 %.
    let p = if before(1) == ' ' { 2 } else { 1 };
    let (prev, prev2) = (before(p), before(p + 1));
    let next = if at(e) == ' ' { at(e + 1) } else { at(e) };
    if "#$€£+©°".contains(prev) || (prev == ')' && prev2.is_ascii_digit()) || "€$£%".contains(next) {
        return false;
    }
    // The whole space-delimited word: URLs, e-mail addresses, #hex colors, long ids.
    // Bounded scans: a word longer than WORD_MAX is never a code's context.
    let lo = s.saturating_sub(WORD_MAX);
    let ws = match c[lo..s].iter().rposition(|&ch| ch == ' ') {
        Some(i) => lo + i + 1,
        None if lo == 0 => 0,
        None => return false,
    };
    let hi = (e + WORD_MAX).min(c.len());
    let we = match c[e..hi].iter().position(|&ch| ch == ' ') {
        Some(i) => e + i,
        None if hi == c.len() => c.len(),
        None => return false,
    };
    let word: String = c[ws..we].iter().collect();
    if ["://", "www.", "@", "=", "/", "#", "&", "_"].iter().any(|p| word.contains(p))
        || word.chars().filter(char::is_ascii_digit).count() > 8
    {
        return false;
    }
    if labeled(l, s, s > 0 && breaks.binary_search(&(s - 1)).is_ok()) {
        return false;
    }
    !OTHER_NUMBER.iter().any(|w| has_word(l, s.saturating_sub(20), s, w))
}

/// "account 482913", "customer no. 4821", "compte n° 4821": the word right before the token (skipping
/// "number", "no.", "#"...) labels it as another kind of number. A `LABELED_THING` doesn't when the token starts a line
/// (`own_line`) or follows "<code word> ... device:" in the same sentence: that introduces the code.
fn labeled(l: &[char], s: usize, own_line: bool) -> bool {
    let from = s.saturating_sub(40);
    let pre: String = l[from..s].iter().collect();
    let word = pre
        .split(' ')
        .rev()
        .map(|w| w.trim_end_matches([':', '#']))
        .filter(|w| !w.is_empty())
        .find(|w| !LABEL_FILLER.contains(w));
    let Some(w) = word else { return false };
    // "l'appareil", "(device"
    let thing = w.rsplit(['\'', '’', '(']).next().unwrap_or(w);
    if !LABELED_THING.contains(&thing) {
        return LABELED.contains(&w);
    }
    let sentence = from + l[from..s].iter().rposition(|c| ".!?".contains(*c)).map_or(0, |i| i + 1);
    let introduces = pre.trim_end().ends_with(&format!("{thing}:")) || pre.trim_end().ends_with(&format!("{thing} :"));
    !own_line && !(introduces && KEYWORDS.iter().any(|k| has_word(l, sentence, s, k)))
}

#[cfg(test)]
mod tests {
    use super::extract;

    /// (sender, subject, body, expected code)
    const FIXTURES: &[(&str, &str, &str, Option<&str>)] = &[
        ("Google", "G-482913 is your Google verification code", "", Some("482913")),
        ("Google", "Your Google verification code",
            "Google\n\nVerify your identity\n\nYour verification code is\n\n  730215  \n\nIf you didn't request this, ignore it.\n© 2026 Google LLC, 1600 Amphitheatre Parkway, Mountain View, CA 94043", Some("730215")),
        ("Microsoft", "Microsoft account security code",
            "Microsoft account\nSecurity code\nPlease use the following security code for the Microsoft account a***@gmail.com.\nSecurity code: 4827193\nIf you don't recognize the Microsoft account a***@gmail.com, you can click here to remove your email address from that account.\nThanks,\nThe Microsoft account team", Some("4827193")),
        ("Steam", "Your Steam account: Access from new computer",
            "Dear gamer42,\nHere is the Steam Guard code you need to login to account gamer42:\n\nF7K2Q\n\nThis email was generated because of a login attempt from a web or mobile device located at 203.0.113.7 (FR).", Some("F7K2Q")),
        ("Discord", "Your Discord verification code", "Hey there,\nYour Discord verification code is: 528 174\nIt expires in 10 minutes.", Some("528174")),
        ("Epic Games", "Code de connexion à 2 facteurs",
            "Epic Games\nEpic Games\nVotre code de connexion à 2 facteurs :\n\n  482913\n\nCe code expirera dans 15 minutes. Si vous n'êtes pas à l'origine de cette demande, modifiez votre mot de passe.", Some("482913")),
        ("Riot Games", "Riot Account Sign-in Code", "Here is your sign-in code:\n\n  694031\n\nThis code expires in 5 minutes. Riot Games, Inc. 12333 W. Olympic Blvd, Los Angeles, CA 90064", Some("694031")),
        ("BNP Paribas", "Votre code de sécurité",
            "Bonjour,\nPour valider votre paiement de 49,90 € chez AMAZON avec votre carte se terminant par 4821, saisissez le code de sécurité suivant : 583920\nCe code est valable 5 minutes. Ne le communiquez à personne.", Some("583920")),
        ("Crédit Agricole", "Code de connexion", "Votre code de connexion à votre espace : 31-82-77 ? Non : votre code de connexion est 318277. Service client : 09 69 39 92 91", Some("318277")),
        ("Amazon", "amazon.fr : Tentative de connexion",
            "Quelqu'un a tenté de se connecter à votre compte.\nPour confirmer votre identité, utilisez le mot de passe à usage unique (OTP) suivant :\n\n209384\n\nNe communiquez jamais ce code.", Some("209384")),
        ("GitHub", "[GitHub] Please verify your device",
            "Hey octocat!\nA sign in attempt requires further verification because we did not recognize your device. To complete the sign in, enter the verification code on the unrecognized device.\n\nDevice: Chrome on Windows\nVerification code: 81723594\n\nIf you did not attempt to sign in to your account, your password may be compromised. Visit https://github.com/settings/security to create a new, strong password.", Some("81723594")),
        ("Instagram", "123 456 is your Instagram code", "Hi, someone tried to log in to your account.", Some("123456")),
        ("PayPal", "Your PayPal code", "PayPal: 7351 is your security code. Don't share your code.", Some("7351")),
        // No code
        ("Newsletter", "Black Friday: up to 70% off!", "Use code SAVE20 at checkout for an extra 20% off. Offer ends 30/11/2026. Shop now: https://shop.example.com/bf?code=SAVE20&utm=1234567", None),
        ("Amazon", "Your Amazon.fr order #405-1234567-7654321 has been shipped",
            "Order confirmation\nOrder #405-1234567-7654321\nTotal: €49.99\nTracking number: 1Z999AA10123456784\nDelivery to 75011 Paris", None),
        ("Receipt", "Your receipt from Example Store", "Payment confirmation\nInvoice no. 20261206\nDate: 06/12/2026 14:32\nAmount paid: $1,234.56\nQuestions? Call 1-800-555-0199 or (555) 123-4567.", None),
        ("Google", "Security alert", "A new sign-in on Windows\nWe noticed a new sign-in to your Google Account on a Windows device. If this was you, you don't need to do anything.\nDecember 6, 2026 at 14:32 (CET)\nParis, France", None),
        ("La Poste", "Votre colis arrive", "Votre colis n° 6A12345678901 arrive demain. Code postal : 75011. Suivi : https://laposte.fr/suivi?code=6A123456", None),
        ("Newsletter", "Our new login page", "We redesigned our login page. Body color is #FF5733; see the 2026 roadmap. Call +33 1 23 45 67 89.", None),
        // M3-10: a sign-in notice with an account number nearby is not a code.
        ("Bank", "New sign-in to your account", "We noticed a new sign-in to your account 48291374 from Windows. If this wasn't you, secure your login now.", None),
        ("Example", "Confirm your login", "Confirm your login attempt for account 7Q4K2M from Chrome.", None),
        // M3-10: lowercase code right after an explicit marker.
        ("Example", "Sign in to Example", "Hi,\nyour code: a7k2p9\nIt expires in 10 minutes.", Some("a7k2p9")),
        // R2-10: markers are whole words; lowercase only after "marker:"/"marker is"; labeled numbers aren't codes.
        ("Example", "Sign in", "Code: PIN1234", Some("PIN1234")),
        ("Example", "Sign in", "Code by a7k2p9", None),
        ("Example", "Security notice", "Verification for account 482913", None),
        // F5: a device / session / version number isn't the code...
        ("Example", "Your verification code for device 1234", "Your verification code is 845921", Some("845921")),
        ("Exemple", "Votre code de vérification pour l'appareil 1234", "Votre code de vérification est 845921", Some("845921")),
        ("Example", "Verify your device", "Device: 1234 Code: 845921", Some("845921")),
        ("Example", "Code request", "Verification for session no. 48213, app version 8020", None),
        // ...but those words often come right before the real one.
        ("Example", "Sign in", "Verification code for your new device: 845921", Some("845921")),
        ("Exemple", "Connexion", "Code de vérification pour votre appareil : 845921", Some("845921")),
        ("Example", "Sign in", "Enter this code on your new device\n\n845921\n\nIt expires soon.", Some("845921")),
    ];

    #[test]
    fn fixtures() {
        assert!(FIXTURES.len() >= 15);
        for (who, subject, body, want) in FIXTURES {
            assert_eq!(extract(subject, body).as_deref(), *want, "{who}: {subject}");
        }
    }

    #[test]
    fn edge_cases() {
        assert_eq!(extract("", "code: 2024").as_deref(), Some("2024"), "year-like right after keyword is a code");
        assert_eq!(extract("", "Your code arrives soon. Copyright 2024 Example").as_deref(), None, "year far from keyword");
        assert_eq!(extract("", "Your code is 123456789").as_deref(), None, "too long");
        assert_eq!(extract("", "Your code is 123").as_deref(), None, "too short");
        assert_eq!(extract("", "Your code is abc123").as_deref(), Some("abc123"), "lowercase alnum right after a marker");
        assert_eq!(extract("", "Your code arrives soon, see build x9y8z7").as_deref(), None, "lowercase alnum not right after a marker");
        assert_eq!(extract("", "code: abcdefg").as_deref(), None, "lowercase letters only");
        let long_subject = format!("Code{}482913", " x".repeat(30));
        assert_eq!(extract(&long_subject, "").as_deref(), None, "subject keyword too far");
        assert_eq!(extract("", "Your code is ABCDEF").as_deref(), None, "letters only");
        assert_eq!(extract("", "Your code is 12.50 or 14:30").as_deref(), None, "price / time");
        assert_eq!(extract("", "Barcode 1234567 printed on the zipcode label").as_deref(), None, "keyword inside a word");
        assert_eq!(extract("Code 111111", "code 222222").as_deref(), Some("111111"), "subject wins");
        assert_eq!(extract("", "Your\u{a0}code:\u{200b} 654\u{a0}321.").as_deref(), Some("654321"), "nbsp + zero-width");
        assert_eq!(extract("", "code 0800 123 4567").as_deref(), None, "phone number groups");
        let far = format!("Your code {} 123456", "x ".repeat(60));
        assert_eq!(extract("", &far).as_deref(), None, "too far from keyword in body");
        assert_eq!(extract("", "Verification: 111111 ... and much later, much later, much later code 222222").as_deref(), Some("222222"), "closest wins");
        assert_eq!(extract("", "Votre code est a7k2p9").as_deref(), Some("a7k2p9"), "French 'est'");
        assert_eq!(extract("", "PIN1234 code").as_deref(), Some("PIN1234"), "no marker inside the token");
        assert_eq!(extract("", "Your code for customer no. 48213").as_deref(), None, "labeled with filler");
    }

    /// M3-08: hostile 256 KiB bodies (the partial fetch size) stay linear.
    #[test]
    fn bounded_on_worst_case_bodies() {
        let n = 262_144;
        let bodies = [
            format!("code {}", "1234_".repeat(n / 5)), // one huge word: unbounded word scans per candidate
            "code 123456 ".repeat(n / 12),              // every token next to a keyword
            "pin a1b2 ".repeat(n / 9),
            "verification ".repeat(n / 13),
            "1 ".repeat(n / 2),
        ];
        let t = std::time::Instant::now();
        for b in &bodies {
            let _ = extract(b, b);
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "took {:?}", t.elapsed());
    }
}
