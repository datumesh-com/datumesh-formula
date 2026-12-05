//! The units of `units.md` (spec-0.4.0) and the unit algebra of SPEC 15.10.
//!
//! The literal lists are copied from the machine-readable blocks of `units.md`.

use std::collections::BTreeMap;

use crate::decimal::Decimal;

/// Currency codes (`units.md` 2.1), withdrawn codes included.
pub const CURRENCIES: &[&str] = &[
    "AED", "AFN", "ALL", "AMD", "AOA", "ARS", "AUD", "AWG", "AZN", "BAM", "BBD", "BDT", "BHD", "BIF", "BMD", "BND",
    "BOB", "BOV", "BRL", "BSD", "BTN", "BWP", "BYN", "BZD", "CAD", "CDF", "CHE", "CHF", "CHW", "CLF", "CLP", "CNY",
    "COP", "COU", "CRC", "CUP", "CVE", "CZK", "DJF", "DKK", "DOP", "DZD", "EGP", "ERN", "ETB", "EUR", "FJD", "FKP",
    "GBP", "GEL", "GHS", "GIP", "GMD", "GNF", "GTQ", "GYD", "HKD", "HNL", "HTG", "HUF", "IDR", "ILS", "INR", "IQD",
    "IRR", "ISK", "JMD", "JOD", "JPY", "KES", "KGS", "KHR", "KMF", "KPW", "KRW", "KWD", "KYD", "KZT", "LAK", "LBP",
    "LKR", "LRD", "LSL", "LYD", "MAD", "MDL", "MGA", "MKD", "MMK", "MNT", "MOP", "MRU", "MUR", "MVR", "MWK", "MXN",
    "MXV", "MYR", "MZN", "NAD", "NGN", "NIO", "NOK", "NPR", "NZD", "OMR", "PAB", "PEN", "PGK", "PHP", "PKR", "PLN",
    "PYG", "QAR", "RON", "RSD", "RUB", "RWF", "SAR", "SBD", "SCR", "SDG", "SEK", "SGD", "SHP", "SLE", "SOS", "SRD",
    "SSP", "STN", "SVC", "SYP", "SZL", "THB", "TJS", "TMT", "TND", "TOP", "TRY", "TTD", "TWD", "TZS", "UAH", "UGX",
    "USD", "USN", "UYI", "UYU", "UYW", "UZS", "VED", "VES", "VND", "VUV", "WST", "XAD", "XAF", "XAG", "XAU", "XBA",
    "XBB", "XBC", "XBD", "XCD", "XCG", "XDR", "XOF", "XPD", "XPF", "XPT", "XSU", "XTS", "XUA", "YER", "ZAR", "ZMW",
    "ZWG", "BGN", "CYP", "EEK", "GRD", "HRK", "LTL", "LVL", "MTL", "ROL", "SIT", "SKK", "TRL",
];

/// Physical units (`units.md` 2.2).
pub const PHYSICAL: &[&str] = &[
    "m", "kg", "s", "A", "K", "mol", "cd", "degC", "m/s", "W", "kWh", "mm", "cm", "km/h", "hPa", "W/m2", "min", "h",
    "d", "km", "deg",
];

/// Ratios and counts (`units.md` 2.3).
pub const RATIOS: &[&str] = &["percent", "permille", "bp", "1", "count", "shares", "pure", "ppm", "ppb"];

/// SI units with their prefixes (`units.md` 2.5).
pub const SI: &[&str] = &[
    "Ym", "Zm", "Em", "Pm", "Tm", "Gm", "Mm", "hm", "dam", "dm", "um", "nm", "pm", "fm", "am", "zm", "ym", "g", "Yg",
    "Zg", "Eg", "Pg", "Tg", "Gg", "Mg", "hg", "dag", "dg", "cg", "mg", "ug", "ng", "pg", "fg", "ag", "zg", "yg", "Ys",
    "Zs", "Es", "Ps", "Ts", "Gs", "Ms", "ks", "hs", "das", "ds", "cs", "ms", "us", "ns", "ps", "fs", "as", "zs", "ys",
    "YA", "ZA", "EA", "PA", "TA", "GA", "MA", "kA", "hA", "daA", "dA", "cA", "mA", "uA", "nA", "pA", "fA", "aA", "zA",
    "yA", "YK", "ZK", "EK", "PK", "TK", "GK", "MK", "kK", "hK", "daK", "dK", "cK", "mK", "uK", "nK", "pK", "fK", "aK",
    "zK", "yK", "Ymol", "Zmol", "Emol", "Pmol", "Tmol", "Gmol", "Mmol", "kmol", "hmol", "damol", "dmol", "cmol",
    "mmol", "umol", "nmol", "pmol", "fmol", "amol", "zmol", "ymol", "Ycd", "Zcd", "Ecd", "Pcd", "Tcd", "Gcd", "Mcd",
    "kcd", "hcd", "dacd", "dcd", "ccd", "mcd", "ucd", "ncd", "pcd", "fcd", "acd", "zcd", "ycd", "Hz", "YHz", "ZHz",
    "EHz", "PHz", "THz", "GHz", "MHz", "kHz", "hHz", "daHz", "dHz", "cHz", "mHz", "uHz", "nHz", "pHz", "fHz", "aHz",
    "zHz", "yHz", "N", "YN", "ZN", "EN", "PN", "TN", "GN", "MN", "kN", "hN", "daN", "dN", "cN", "mN", "uN", "nN", "pN",
    "fN", "aN", "zN", "yN", "Pa", "YPa", "ZPa", "EPa", "PPa", "TPa", "GPa", "MPa", "kPa", "daPa", "dPa", "cPa", "mPa",
    "uPa", "nPa", "pPa", "fPa", "aPa", "zPa", "yPa", "J", "YJ", "ZJ", "EJ", "PJ", "TJ", "GJ", "MJ", "kJ", "hJ", "daJ",
    "dJ", "cJ", "mJ", "uJ", "nJ", "pJ", "fJ", "aJ", "zJ", "yJ", "YW", "ZW", "EW", "PW", "TW", "GW", "MW", "kW", "hW",
    "daW", "dW", "cW", "mW", "uW", "nW", "pW", "fW", "aW", "zW", "yW", "C", "YC", "ZC", "EC", "PC", "TC", "GC", "MC",
    "kC", "hC", "daC", "dC", "cC", "mC", "uC", "nC", "pC", "fC", "aC", "zC", "yC", "V", "YV", "ZV", "EV", "PV", "TV",
    "GV", "MV", "kV", "hV", "daV", "dV", "cV", "mV", "uV", "nV", "pV", "fV", "aV", "zV", "yV", "F", "YF", "ZF", "EF",
    "PF", "TF", "GF", "MF", "kF", "hF", "daF", "dF", "cF", "mF", "uF", "nF", "pF", "fF", "aF", "zF", "yF", "Ohm",
    "YOhm", "ZOhm", "EOhm", "POhm", "TOhm", "GOhm", "MOhm", "kOhm", "hOhm", "daOhm", "dOhm", "cOhm", "mOhm", "uOhm",
    "nOhm", "pOhm", "fOhm", "aOhm", "zOhm", "yOhm", "Wb", "YWb", "ZWb", "EWb", "PWb", "TWb", "GWb", "MWb", "kWb",
    "hWb", "daWb", "dWb", "cWb", "mWb", "uWb", "nWb", "pWb", "fWb", "aWb", "zWb", "yWb", "lm", "Ylm", "Zlm", "Elm",
    "Plm", "Tlm", "Glm", "Mlm", "klm", "hlm", "dalm", "dlm", "clm", "mlm", "ulm", "nlm", "plm", "flm", "alm", "zlm",
    "ylm", "lx", "Ylx", "Zlx", "Elx", "Plx", "Tlx", "Glx", "Mlx", "klx", "hlx", "dalx", "dlx", "clx", "mlx", "ulx",
    "nlx", "plx", "flx", "alx", "zlx", "ylx", "Bq", "YBq", "ZBq", "EBq", "PBq", "TBq", "GBq", "MBq", "kBq", "hBq",
    "daBq", "dBq", "cBq", "mBq", "uBq", "nBq", "pBq", "fBq", "aBq", "zBq", "yBq", "Gy", "YGy", "ZGy", "EGy", "PGy",
    "TGy", "GGy", "MGy", "kGy", "hGy", "daGy", "dGy", "cGy", "mGy", "uGy", "nGy", "pGy", "fGy", "aGy", "zGy", "yGy",
    "Sv", "YSv", "ZSv", "ESv", "PSv", "TSv", "GSv", "MSv", "kSv", "hSv", "daSv", "dSv", "cSv", "mSv", "uSv", "nSv",
    "pSv", "fSv", "aSv", "zSv", "ySv", "kat", "Ykat", "Zkat", "Ekat", "Pkat", "Tkat", "Gkat", "Mkat", "kkat", "hkat",
    "dakat", "dkat", "ckat", "mkat", "ukat", "nkat", "pkat", "fkat", "akat", "zkat", "ykat", "L", "YL", "ZL", "EL",
    "PL", "TL", "GL", "ML", "kL", "hL", "daL", "dL", "cL", "mL", "uL", "nL", "pL", "fL", "aL", "zL", "yL",
];

/// Tonnes (`units.md` 2.6).
pub const TONNE: &[&str] = &["t", "kt", "Mt", "Gt"];

/// Calendar units `wk`, `mo`, `a` (`units.md` 2.6).
pub const TIME: &[&str] = &["wk", "mo", "a"];

/// Areas, volumes and energy (`units.md` 2.6).
pub const FIXED: &[&str] = &["m2", "km2", "m3", "ha", "Wh", "MWh", "GWh", "TWh", "PWh"];

/// Whether `s` is a currency code of `units.md` 2.1.
pub fn is_currency(s: &str) -> bool {
    CURRENCIES.contains(&s)
}

/// Whether `s` is a literal unit of `units.md` (section 2), index units included.
pub fn is_unit(s: &str) -> bool {
    is_literal(s) || is_index_unit(s)
}

/// Whether `s` is one of the 727 literal units of `units.md` (every block but the index units).
pub fn is_literal(s: &str) -> bool {
    [CURRENCIES, PHYSICAL, RATIOS, SI, TONNE, TIME, FIXED].iter().any(|group| group.contains(&s))
}

/// Whether `s` is a valid index unit (`units.md` 2.4): `index:<period>=<value>`, a real year,
/// month or day from 0001, a canonical value greater than zero, at most 64 characters.
pub fn is_index_unit(s: &str) -> bool {
    if s.len() > 64 {
        return false;
    }
    let Some(rest) = s.strip_prefix("index:") else { return false };
    let Some((period, value)) = rest.split_once('=') else { return false };
    let ok_period = match period.len() {
        4 => digits(period) && &period[..4] != "0000",
        7 => {
            digits(&period[..4]) && &period[4..5] == "-" && digits(&period[5..7]) && &period[..4] != "0000" && {
                let m: u32 = period[5..7].parse().unwrap_or(0);
                (1..=12).contains(&m)
            }
        }
        10 => crate::calendar::Date::parse(period).is_some(),
        _ => false,
    };
    ok_period && Decimal::parse(value).is_some_and(|v| !v.is_negative() && !v.is_zero())
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Every literal unit that can follow a number as a suffix (all but `1`), longest first.
pub(crate) fn suffix_units() -> &'static [&'static str] {
    use std::sync::OnceLock;
    static U: OnceLock<Vec<&'static str>> = OnceLock::new();
    U.get_or_init(|| {
        let mut v: Vec<&'static str> = CURRENCIES
            .iter()
            .chain(PHYSICAL)
            .chain(RATIOS)
            .chain(SI)
            .chain(TONNE)
            .chain(TIME)
            .chain(FIXED)
            .copied()
            .filter(|u| *u != "1")
            .collect();
        v.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        v
    })
}

/// A unit of the checker (15.10): a map from atoms to non-zero integer exponents. An atom is a
/// literal unit (indivisible: `kWh`, `m/s`) or `arg:<name>`. The empty map is `1`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Unit(pub(crate) BTreeMap<String, i64>);

impl Unit {
    /// The dimensionless unit `1`.
    pub fn one() -> Unit {
        Unit(BTreeMap::new())
    }

    /// One atom to the first power (`"1"` is the empty unit).
    pub fn atom(a: &str) -> Unit {
        let mut m = BTreeMap::new();
        if a != "1" {
            m.insert(a.to_string(), 1);
        }
        Unit(m)
    }

    /// Whether this is `1`.
    pub fn is_one(&self) -> bool {
        self.0.is_empty()
    }

    /// The product (`sign` 1) or quotient (`sign` -1).
    pub fn mul(&self, other: &Unit, sign: i64) -> Unit {
        let mut m = self.0.clone();
        for (a, e) in &other.0 {
            let v = m.get(a).copied().unwrap_or(0) + sign * e;
            if v == 0 {
                m.remove(a);
            } else {
                m.insert(a.clone(), v);
            }
        }
        Unit(m)
    }

    /// Every exponent multiplied by `n`.
    pub fn pow(&self, n: i64) -> Unit {
        if n == 0 {
            return Unit::one();
        }
        Unit(self.0.iter().map(|(a, e)| (a.clone(), e * n)).collect())
    }

    /// Every exponent halved, if all are even.
    pub fn sqrt(&self) -> Option<Unit> {
        if self.0.values().any(|e| e % 2 != 0) {
            return None;
        }
        Some(Unit(self.0.iter().map(|(a, e)| (a.clone(), e / 2)).collect()))
    }

    /// The single literal atom to the first power, if the unit is exactly that.
    pub fn single(&self) -> Option<&str> {
        if self.0.len() == 1 {
            let (a, e) = self.0.iter().next()?;
            if *e == 1 {
                return Some(a);
            }
        }
        None
    }

    /// The text of the vectors' `returns.unit`: atoms in ascending order, separated by a space,
    /// each with `^<exponent>` unless it is 1; `1` for the empty unit.
    pub fn text(&self) -> String {
        if self.0.is_empty() {
            return "1".to_string();
        }
        let parts: Vec<String> =
            self.0.iter().map(|(a, e)| if *e == 1 { a.clone() } else { format!("{a}^{e}") }).collect();
        parts.join(" ")
    }
}
