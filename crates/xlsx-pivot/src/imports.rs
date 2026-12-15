//! Value-only table imports for the renderer and desktop. The host supplies
//! WHATWG decoders, cancellable input windows and archive compression.
mod csv;
mod html;
mod worksheet;

use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};
const ROWS: usize = 1_048_576;
const COLS: usize = 16_384;

// The 700 common syllables used to distinguish Korean prose from other
// East Asian encodings that happen to decode to rare Hangul.
static COMMON: LazyLock<HashSet<char>> = LazyLock::new(|| {
    concat!(
"이다는의에한로을하가서기은대지고사어으국를인도시년과적수자정구제있부리학교전나일주되해스장역경라었화들원아중만공상계와며성관문동등여그보개선",
"유식용세비영민위조명회했게터산분치연소면방반거통된울미발음생업재행법월단진육체간드러운우포피종요것였양르할차무당강모신데실작커후오마심프현료",
"물내트따병표설특남외초야점같른력각타축건권함본또술형출안천립많때준려두류별더래바예록카급입호평금매태근능임크향불추최레목환결약파독루및군노까",
"합말북속않광배석론열격니직히처았언품판컴퓨달험증키받악활령규곳철디련접질편알존람높메족든확집청복습량늘없감변헌승저졌필던율총토난새항채택럽져",
"골쓰버팀름측순페코란쟁네박송림탄올날범번린칙참션볼베줄퍼브온창책투견백맞뒤균쳐황패글겨절색쪽농랑담티플효누억객칭넘픽왔득너뜻워께징률왕써갈찰",
"얻협밀낮탐츠획례앙암벌돌탈테랜념램충큰났검논망혁취응착친밖삼층융잡될완곡궁즈김락갖휘폐킥극널걸넓컵애살럼블침클못맥훈탕꾸케머앞움길찾먹링센떤",
"므막롯텔잔맹빈잠폭닌런털엔혼봉빌옮손슬잘찬허륙팅몇숙압킨템좌뿐염좋떻풍즉렸빠겼핵촉갔놓느잉웨넷끝희켰덕첫틴볶익윤욱켜먼녹턴잇춘씨팔째퇴긴흐둘",
"낸홍힘괄둔흔흥몰맛풋휴척릴맡톤렵슈헤렇괴섭쇄혹씩끼콩뉴캐넣섰릉웃뀌렌븐쳤몽밍벨즘벽떨엄섬냉콘돈옥액읍혈떠묘옛헐눈텍숫덜킹렀붙략귀뉘쿠겪촌녀쓴",
"읽푸틀밝앗랐웠싸값롭뉜갑왜졸랫콜셈킬잎혀룬혜곤슷텐욕랍컨릭큼홈칼얼듬헬셀끌엑님델폴놀십몸칠짓짧춰셔빛좁촬낱삶땅붕맺엇힌빼낙됨썼멘궐죄핑즐돕핸",
"윈뢰짐룹멸탁겸답뤄싱봄켓굴춤롤곽죽흑쇼냈닥낳핀혔섞샤멀꽃흡듣쉬폰뜨쿨굽뛰옐곧맨됐벗돼빚섯늦컬꼽풀칸밤꺼멈팬앤즌튜낼짜깔렬낀눌깊뚜싼찍빨젠뽑톨",
).chars().collect()
});

fn score(text: &str) -> Value {
    let mut points = 0i64;
    let (mut non_ascii, mut hangul, mut common) = (0, 0, 0);
    for c in text.chars() {
        if !c.is_ascii() {
            non_ascii += 1
        }
        if ('\u{ac00}'..='\u{d7a3}').contains(&c) {
            hangul += 1;
            common += usize::from(COMMON.contains(&c));
        }
        points += match c {
            '\u{fffd}' => -20,
            '\n' | '\r' | '\t' => 1,
            '\0'..='\u{1f}' => -10,
            ' '..='~' => 1,
            '\u{ff61}'..='\u{ff9f}' => -2,
            '\u{3000}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{ff00}'..='\u{ffef}' => 2,
            _ => 0,
        };
    }
    json!({"points":points,"hangul":hangul,"common":common,"nonAscii":non_ascii})
}

fn utf16(bytes: &[Value]) -> Value {
    let (mut pairs, mut even, mut odd) = (0, 0, 0);
    for [first, second] in bytes.as_chunks::<2>().0.iter().take(512) {
        pairs += 1;
        even += usize::from(first.as_u64() == Some(0));
        odd += usize::from(second.as_u64() == Some(0));
    }
    if pairs < 2 || (even + odd) * 10 < pairs {
        Value::Null
    } else if odd >= even {
        json!("utf-16le")
    } else {
        json!("utf-16be")
    }
}

pub fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    let arg = |i| args.get(i).unwrap_or(&Value::Null);
    let text = |i| arg(i).as_str().ok_or("Expected import text.");
    let list = |i| arg(i).as_array().ok_or("Expected import array.");
    match name {
        "imports.sniff" => Ok(csv::sniff(text(0)?)),
        "imports.scan" => csv::scan(
            text(0)?,
            text(1)?,
            arg(2).as_bool().unwrap_or(false),
            text(3)?,
            arg(4),
        ),
        "imports.numeric" => Ok(json!(csv::numeric(text(0)?))),
        "imports.quoted" => Ok(json!(csv::quoted(text(0)?))),
        "imports.escape" => Ok(Value::String(worksheet::escape(text(0)?))),
        "imports.score" => Ok(score(text(0)?)),
        "imports.utf16" => Ok(utf16(list(0)?)),
        "imports.frame" => worksheet::frame(arg(0), list(1)?),
        "imports.rows" => worksheet::rows(list(0)?, arg(1).as_u64().unwrap_or_default()),
        "imports.workbook" => worksheet::workbook(list(0)?),
        "imports.entities" => Ok(Value::String(html::entities(text(0)?))),
        "imports.html" => html::parse(text(0)?),
        "imports.probe" => Ok(Value::Bool(html::probe(text(0)?))),
        "imports.charset" => html::charset(text(0)?),
        "imports.names" => html::sheet_names(list(0)?, text(1)?),
        _ => Err(format!("Unknown import function: {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_finishes_only_whole_records_and_counts_utf16_offsets() -> Result<(), String> {
        let first = csv::scan("😀;1\r\n\"part\n", ";", false, "read", &Value::Null)?;
        assert_eq!(first["consumed"], 6);
        assert_eq!(first["batch"], json!([["😀", "1"]]));
        let next = csv::scan("\"part\n2\";3\r\n;;", ";", true, "read", &first["state"])?;
        assert_eq!(next["batch"], json!([["part\n2", "3"], 3]));
        assert_eq!(next["state"]["rows"], 2);
        assert_eq!(next["state"]["columns"], 2);
        Ok(())
    }

    #[test]
    fn width_agreement_ignores_trailing_blank_records_across_pages() -> Result<(), String> {
        let first = csv::scan("title\na;b\r\n1;2\r", ";", false, "guard", &Value::Null)?;
        assert_eq!(first["consumed"], 11);
        let last = csv::scan("1;2\r\n;;;\n;;\n", ";", true, "guard", &first["state"])?;
        assert_eq!(last["state"]["last_width"], 2);
        assert_eq!(last["state"]["agree"], true);
        Ok(())
    }

    #[test]
    fn rejects_oversized_spans_and_malformed_merge_attributes() {
        assert!(html::parse("<table><tr><td colspan=99999 rowspan=99999>x</table>").is_err());
        for range in ["A1:XFE1", "A1:B1048577", "A1:B1\"/><extra/>"] {
            assert!(worksheet::frame(&Value::Null, &[json!(range)]).is_err());
        }
    }

    #[test]
    fn imported_text_cannot_create_elements_or_formulas() -> Result<(), String> {
        let result = worksheet::rows(
            &[json!(["</t><f>1</f>", "=2+3", "_x0000_\0", "=\"012\""])],
            0,
        )?;
        let xml = result["xml"][0]
            .as_str()
            .ok_or("Expected a worksheet row")?;
        assert!(xml.contains("&lt;/t&gt;&lt;f&gt;1&lt;/f&gt;"));
        assert!(xml.contains(">_x005F_x0000__x0000_</t>"));
        assert!(xml.contains(">012</t>"));
        assert!(xml.contains(">=2+3</t>"));
        assert!(!xml.contains("<f>"));
        Ok(())
    }
}
