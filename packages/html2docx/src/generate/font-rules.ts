export const FONT_RULES: Array<[RegExp, string]> = [
  [/jetbrains|consolas|menlo|courier|mono/i, 'Consolas'],
  [/fredoka/i, 'Arial Rounded MT Bold'],
  [
    /brush script|lucida handwriting|pacifico|dancing script|great vibes|cursive|comic sans/i,
    'Segoe Script',
  ],
  [/dm serif|playfair|cormorant/i, 'Georgia'],
  [/archivo|bebas|oswald/i, 'Arial Narrow'],
  [/malgun|맑은/i, 'Malgun Gothic'],
  [/yu gothic|meiryo|hiragino kaku|ms gothic|noto sans jp/i, 'Yu Gothic'],
  [/batang|바탕|noto serif kr/i, 'Batang'],
  [/yu mincho|ms mincho|hiragino mincho|noto serif jp/i, 'Yu Mincho'],
  [
    /noto sans cjk|noto sans sc|noto sans tc|noto sans kr|yahei|pingfang|heiti|source han sans|\u5fae\u8f6f\u96c5\u9ed1|\u9ed1\u4f53/i,
    'Microsoft YaHei',
  ],
  [
    /noto serif cjk|noto serif sc|songti|stsong|simsun|kaiti|fangsong|source han serif|\u5b8b\u4f53/i,
    'SimSun',
  ],
  [/arial unicode/i, 'Arial Unicode MS'],
  [/arial|helvetica|verdana|tahoma|segoe|roboto|inter|lato|open sans|sans/i, 'Arial'],
  [/times|georgia|garamond|cambria|palatino|book antiqua|serif/i, 'Times New Roman'],
  [/.*/, 'Arial'],
]
