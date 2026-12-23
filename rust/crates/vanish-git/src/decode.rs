//! Turns what git printed into text. Git emits file bytes as stored, so a source file in a legacy
//! Chinese or Korean encoding must not garble the UTF-8 paths and files around it.

use encoding_rs::{DecoderResult, EUC_KR, Encoding, GB18030};

// Characters a text is likely to use, limited to the byte pairs GB2312 and KS X 1001 share (lead
// 0xB0-0xC8), where the same bytes are a Chinese character in one and a Hangul syllable in the other.
const COMMON_HANZI: &str = "丁七三不丑且丘丛东丢两个丰串临丹丽举乃久么乎乏乐乔乘九买乱乳乾了二亏互井交产京亮亲人仁仅仆仇今介仍从仓付代令们件价任份仿企伏伐伙会传伦伯估伴但低何佛你佩佳例供侧侯侵便促俄俊俘保俩俱倍倒候借倾假偏健偶偿傅储催傲儒儿充光克免党入全八公六兰共关兵其具典兼内冈册冒军农冠冬冯冰冲决况冷冻净凉凌减凝几凡凤凭凯出击函刀分切刊划列刘刚创初判利别到券刺刻剂前剑剥剧剪副割力劝办功加劣动努劫励劲劳勃勉勒勤勾包匆化北匙匠匹区千半华卑单卖南博卜卡卢即却卵卷卿厂历厉厚去参叉及反发取变叛叠口古句另叫可号吃各合吉吊名后吕吗君否吧吨含启吵吹呆呈告呢呵呼命和咐咳哀品哈哥哦哩哪哭哼唇唉唤唱啊啦喉喊喘喝喷嘉嘛器囊回困固国圈地场均坏块坚坡垂埃埋城培基堆堡堪塞境墓墙墨壁壳处备复多够大夫夸夹夺奇奈奉奋契奔奖奥女奴奶奸好如妇妈妙妨妮妹妻姆姐姑娘娜婆婚媒嫁孔存孟季孤孩宁安宏官定宝客宫害家容宽宾寂寄密富寒察寸对导封将尔尖尘尝就尺尼尽尿局层居屈届屏履岂岗岛岸峰崇崩嵌川工巧巨差己巴币布帕帝带帮常帽幅幕干平年并幻广庆床库底店庙府庞废度康廉廊建开弃弄弗弟弥弱弹强归当录彩彭彻彼径待很律得德必忌忍忙快念忽怀怒怕怖怜急怪恋恐恒恢恨恩恭恰恶恼悄悔患您悲情惊惑惠惧惨惩惯愁感愤慈慌慕慢慧懂懒戈成戒或截戴户房扁才扑打扔扣扩扭扮扯扰扶批承技把抖抗抚抛抢护报披抱抵抹抽担拆拉拍拒拔拘拜拟拦拨括拳拼拿持挂按挡挤挥挨捏捕换据捷掉排掠接控措描插揭搞搬搭摆摩摸撒撤播操擎擦改攻放故敌敏救教敢敦敬敲斑斗料斤斥断方旁旅旗既日旦旧昂昆昌明昏春晃晋晨普景晴晶暖暗暴曲更曹曼朋服朗朝期木末本朴朵机权杆李材村杜杠来杯杰板极构林枚果枪架柏某染柔柜柠查柯柳柴标栏核根格桂框案档桥梁梅梦检棉棋棵楚楼概模横橙欠次欢欧欺款歉歌此步歧歼残段殿毁母每毒比毕毛毫民气氛求汇汉汗江池汽沉沟没河泉泊法泛泡波泥泪洁洛洞津洪活派流浅测济浑浓浩浪浮海润涵淡混清渐渠渡港渴湖溃溜滑滚满滤滴漂漏漠漫潘潜潮澳激灌火灭灯灰灵炉炮点炼烂烈烦热焦然煤燃爆爬爱爵父爸爹片版牌牛牢牧牵犯狂狐狗狠独狸狼猎猛猜猫率玛玫环玲玻班球理琴瑞璃瓜瓶甘甲电男画畅界留略番疆疗疯疲疾病痕癌登白百的皆皇皮盆监盒盖盗盘盟目盯盲盾眉看眠睛督瞧瞪矛短矮矿码破础确碍碰磁磨礼票祭祸禁福离秋科秒秘秦积称程稿穆究穷空穿窃窗立竞竟竭端笔符第笼等答策筹签简管箭篇篷簿籍米类粉粒粗粮粹精糊紧累繁纠红级纪纯纲纳纷纽练经绑结绕绘给络绝继绩绿缓编缝缠缴缺罗罚罢美群翅翠翰翻老考而耐耕耗耳聊联聚聪肉肌肚肝肠股肤肥肩肯肺胆背胖胞胡胶能脆脉脊脑脚脸腊腐腔腹膀膜臂臣臭航般舰舱船良艰艾节芬花芳苍苗若苦范茨茫茶草荐荒荡荣荷莉莫莱莲获菌菜菲萨落葛葡董蒂蒋蒙蓝蔽薄藏虎虑虫蛋蛮蜂蜜融街衡补表衬袋被裁裂裤裹覆见观规览觉角解触警计订认让记讲论访评词诚话诞该请诺读课调谅谋谨谱谷豆豪貌贝负贡财败货贫购贯贵贷贸费贺贾赋赌赐赔赖赛赤赫赴赶起趁超趋趣跌跑距跟跨跪路践踩躲车轨轮软轰轻较辅辆辈辉辑辞辨辩辱边辽达迁过迈近返还进连迟迪迫迷迹逆递逗逻逼遍道遣避邓那邦邻郎部郭都配酒酬酷采里量金鉴钢钩钮钱铃铭铰铺链锅锋锐错锚锦键锯镜长门闭闯间闷闹阁阔队防阶阿附际陆陈降除陪陵隆隔隶难集雇雕零雷霍露霸青静靛非靠面革韩顶顾顿颁领颇颈频颗额颤风飘飞餐饭饱饿馆馈马驰驱驳驾骂骑骗骨高鬼魂魔鲁鲍鸟鸡鸣鸿鹏鹿麦麻黄黎黑默鼓鼻齐齿龄龙";
const COMMON_HANGUL: &str = "가각간갈감갑값강갖같개객갱거건걷걸검것게겠겨격겪견결겼경곁계고곧골곳공과관괄광괜교구국군굴굵권귀규균그극근글금급기긴길김깁깅깊까깔깜깨꺼껐께꼭꼴꾸꿀꿈뀌뀐뀔뀝끄끊끌끔끝나낙난날남납났낭낮내낸낼냄냅냈너널넓넘넣네넥넷녁년념녕노녹논놀농높놓뇌누눈눌뉴느는늘능니닌님닙닝다단닫달담답당닿대댓더덕던덜덮데덴델도독돈돌돕동되된될됨됩두둘둡뒤듈드득든듣들듦듬듭듯등디딧딩따딸땅때떠떤떻또똑뛰뛴뛸뜀뜁뜨뜻띄라락란랄람랍랑래랙랜램랩랫략량러런럴럼럽렇레렉렌렛려력련렬렴렵렸령례로록론롤롬롭롱뢰료룡루룬룰룹류률륨르른를름릅리릭린릴림립릿링마막만많말맛망맞맡매맨맹머먹먼멀멈멋메멘며면명몇모목몰몸못묘무묶문묻물뭇뮤뮬므미민밀밋밍및밑바박밖반받발밝밤밥방배백버번벌범법벗베벤벨벽변별병보복본볼봄봅봇봉부북분불붙뷰브블비빈빌빛빠빨빼뺀뺍뻐뽑뿐쁘사삭산살삼상새색샌샘생샷섀서석선설섬섯성세섹센셀셈셋셔션셨셸소속손솔솟송쇠쇼수숙순술숨숫쉬쉼쉽슈스슨슬습승시식신실싫심싱싶싸싹쌍쌓써썼쓰쓴쓸씁씨씩씬아악안앉않알암압았앙앞애액앨앱야약얇양어억언얻얼엄업없엇었에엔엘여역연열엶엽였영옆예오옥온올옮옴옵와완왔왕왜외왼요욕용우운울움웃워원월웠웨웹위유육윤율융으은을음응의이익인일읽잃임입있잊자작잔잘잠잡장재저적전절점접정제젝젠져졌조족존좁종좋좌죄주죽준줄줌줍중줘쥐즈즉즐즘증지직진질짐집징짚짜짝짧째쪼쪽찍차착찬찮찰참찼창찾채책챌챙처척천철첨첩첫청체쳇쳐초촉촌총최추축출춤춥충춰췄췌취츠측층치칙친칠침칩칭카칵캐캔캘캡커컨컬컴케켓켜켠켤켬켰코콘콜쿄쿠쿼퀘퀴큐크큰클큼큽키킬킵킹타탁탄탈탐탑태택탬탭터턴털테텍텐템토톡톤톱통퇴투툴튀튜트특튼틀티틱틸팀팁팅파판팔팝패팩팬퍼페펴편펼평포폭폰폴폼표푸푼풀품풍퓨프픈플피픽핀필핑하학한할함합핫항해핵핸햇했행향허헌험헤혀혁현혈협혔형혜호혼홀홈홍화확환활황회획횟효후훅훈훌훨휘휴흐흑흔흘흡흥희흰히힌힐힘힙";

const DIFF_FILE_HEADER: &[u8] = b"diff --git ";

/// Decodes one stream of git output. `truncated` says a byte limit cut its end, so an incomplete
/// last character is not evidence of another encoding.
pub(crate) fn git_text(bytes: Vec<u8>, truncated: bool) -> String {
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return text,
        Err(error) => error.into_bytes(),
    };
    if let Some(text) = strict(&bytes, truncated) {
        return text;
    }
    decode_by_line(&bytes, truncated)
}

/// UTF-8, or `None` when the bytes are something else.
fn strict(bytes: &[u8], truncated: bool) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(error) if truncated && error.error_len().is_none() => {
            let valid = String::from_utf8_lossy(&bytes[..error.valid_up_to()]);
            Some(format!("{valid}\u{FFFD}"))
        }
        Err(_) => None,
    }
}

fn is_utf8(line: &[u8], truncated: bool) -> bool {
    match std::str::from_utf8(line) {
        Ok(_) => true,
        Err(error) => truncated && error.error_len().is_none(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Any,
    Old,
    New,
}

/// Decodes per LF line or NUL record. The lines of one file (or diff file section) share one guess,
/// because one short line rarely tells CP949 from GB18030; a NUL record is one path of its own.
fn decode_by_line(bytes: &[u8], truncated: bool) -> String {
    let mut groups: Vec<Vec<&[u8]>> = Vec::new();
    let mut group: Vec<&[u8]> = Vec::new();
    for line in bytes.split_inclusive(|&byte| byte == b'\n' || byte == 0) {
        if !group.is_empty() && line.starts_with(DIFF_FILE_HEADER) {
            groups.push(std::mem::take(&mut group));
        }
        group.push(line);
        if line.ends_with(&[0]) {
            groups.push(std::mem::take(&mut group));
        }
    }
    if !group.is_empty() {
        groups.push(group);
    }

    let mut text = String::with_capacity(bytes.len());
    let group_count = groups.len();
    for (group_index, lines) in groups.into_iter().enumerate() {
        let is_cut =
            |index: usize| truncated && group_index + 1 == group_count && index + 1 == lines.len();
        if let [line] = lines.as_slice()
            && let Some(decoded) = strict(line, is_cut(0))
        {
            text.push_str(&decoded);
            continue;
        }
        // The old and new file versions in a diff section may use different encodings.
        let is_diff = lines[0].starts_with(DIFF_FILE_HEADER);
        let side_of = |line: &[u8]| match line.first() {
            Some(b'-') if is_diff => Side::Old,
            Some(b'+') if is_diff => Side::New,
            _ => Side::Any,
        };
        let mut any = Detector::new();
        let mut old = Detector::new();
        let mut new = Detector::new();
        for (index, line) in lines.iter().enumerate() {
            if is_utf8(line, is_cut(index)) {
                continue;
            }
            let side = side_of(line);
            if side != Side::New {
                old.push(line);
            }
            if side != Side::Old {
                new.push(line);
            }
            any.push(line);
        }
        let (any, old, new) = (any.encoding(), old.encoding(), new.encoding());
        for (index, line) in lines.iter().enumerate() {
            let legacy = match side_of(line) {
                Side::Any => any,
                Side::Old => old,
                Side::New => new,
            };
            match strict(line, is_cut(index)) {
                Some(decoded) => text.push_str(&decoded),
                None => {
                    let (decoded, _) = legacy.decode_without_bom_handling(line);
                    if decoded.contains('\u{FFFD}') {
                        text.push_str(&String::from_utf8_lossy(line));
                    } else {
                        text.push_str(&decoded);
                    }
                }
            }
        }
    }
    text
}

/// Nearly every CP949 byte pair is also valid GB18030, so a decode that succeeds says nothing. The
/// bytes are Korean only when they read as more ordinary Korean than Chinese.
struct Detector {
    korean: Option<encoding_rs::Decoder>,
    chinese: encoding_rs::Decoder,
    hangul: usize,
    hanzi: usize,
}

impl Detector {
    fn new() -> Self {
        Self {
            korean: Some(EUC_KR.new_decoder_with_bom_removal()),
            chinese: GB18030.new_decoder_with_bom_removal(),
            hangul: 0,
            hanzi: 0,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        let Some(korean) = self.korean.as_mut() else {
            return;
        };
        let capacity = korean
            .max_utf8_buffer_length_without_replacement(bytes.len())
            .unwrap_or(bytes.len() * 3 + 3);
        let mut text = String::with_capacity(capacity);
        let (result, _) = korean.decode_to_string_without_replacement(bytes, &mut text, false);
        if matches!(result, DecoderResult::Malformed(..)) {
            self.korean = None;
            return;
        }
        for character in text.chars().filter(|c| !c.is_ascii()) {
            if COMMON_HANGUL.contains(character) {
                self.hangul += 1;
            } else if matches!(character, '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}') {
                // Hanja, which Korean text rarely holds and most Chinese text decodes to.
                self.hanzi += 1;
            }
        }
        let capacity = self
            .chinese
            .max_utf8_buffer_length(bytes.len())
            .unwrap_or(bytes.len() * 3 + 3);
        let mut chinese = String::with_capacity(capacity);
        let _ = self.chinese.decode_to_string(bytes, &mut chinese, false);
        self.hanzi += chinese
            .chars()
            .filter(|c| !c.is_ascii() && COMMON_HANZI.contains(*c))
            .count();
    }

    fn encoding(&self) -> &'static Encoding {
        if self.korean.is_some() && self.hangul > 1 && self.hangul > self.hanzi {
            EUC_KR
        } else {
            GB18030
        }
    }
}
