const base = "https://learnenglish.britishcouncil.org/free-resources/";
const links = {
  a: "grammar/a1-a2", b: "grammar/b1-b2", c: "grammar/c1",
  w: "writing/c1", r: "reading/b2", s: "speaking/b1", v: "vocabulary",
};

// Each pair contains the correct response first. Vary its displayed position by lesson.
function lesson(title, line, meaning, rule, tip, question, correct, other, why, exercise, example, ref="a") {
  return [title,line,meaning,rule,tip,question,[correct,other],0,why,exercise,example,base+links[ref]];
}

export function englishPath(old) {
  const L = lesson;
  return [
    ["零基础 · 读音与第一句话", [
      L("字母与发音","A, B, C. A cat sits on a mat.","一只猫坐在垫子上。","英语有 26 个字母。字母名和它在单词里的发音可以不同。a 的字母名是 /eɪ/，cat 里读 /æ/。","先读 /k/、/æ/、/t/，再连成 cat。换掉开头的音练 mat。","哪个词和 cat 押韵？","mat","name","cat 和 mat 的结尾都是 /æt/。","用 hat 替换 mat 并大声读出来。","A cat sits on a hat.","v"),
      L("元音与轻重音","I see a ship. I see a sheep.","我看见一艘船。我看见一只羊。","ship 的 /ɪ/ 和 sheep 的 /iː/ 音质不同。先慢读两个词，再听整句。","重读 ship 或 sheep，a 通常弱读为 /ə/。不必逐字用同样的力气。","哪个词表示船？","ship","sheep","ship 是船，sheep 是羊。","把两句连起来，在两个名词上加重音。","I see a ship and a sheep.","v"),
      L("问候与自我介绍","Hi, I am Jo. You are Sam.","你好，我是乔。你是萨姆。","I、you 表示人，am、are 把人和身份连起来。I 配 am，you 配 are，he、she、it 配 is。","口语里 I am 常缩成 I'm，you are 缩成 you're。","I ___ Sam.","am","is","第一人称单数配 am。","打个招呼并介绍自己的名字。","Hi, I'm Lin."),
      L("名词与数量","I have an apple and two books.","我有一个苹果和两本书。","单数可数名词前常用 a 或 an。看后面第一个音是否为元音。多个物品常在名词后加 s。","an hour 的 h 不发音，a university 的首音是 /j/。","___ orange","an","a","orange 以元音开头。","说出一个橙子和三支笔。","I have an orange and three pens."),
      L("位置与指示","This is my bag. Those are your keys.","这是我的包。那些是你的钥匙。","this、that 指单数，these、those 指复数。this 和 these 常用于近处。","my、your 表示所属关系，放在名词前。","___ are my pens here.","These","This","pens 为复数，here 表示近处。","介绍近处的一本书和远处的两只包。","This is a book. Those are two bags."),
      old[0],
    ]],
    ["基础 · 日常交流", [
      old[1],
      L("否定与简答","I don't eat meat. Does Jo eat fish? Yes, she does.","我不吃肉。乔吃鱼吗？吃。","一般现在时普通动词用 do not、does not 否定，后面用动词原形。","口语缩写 don't 和 doesn't。简答时重复助动词。","He doesn't ___ coffee.","drink","drinks","人称变化已经体现在 does 上。","问同伴是否喝茶并作否定回答。","Do you drink tea? No, I don't."),
      L("时间与地点","We meet at six on Friday in the park.","我们星期五六点在公园碰面。","具体时刻常用 at，星期几常用 on，在一个区域内常用 in。","把 at six、on Friday、in the park 当作三个意群。","___ Monday morning","on","at","具体某一天的早晨用 on。","改成周一九点在图书馆见。","We meet at nine on Monday in the library."),
      L("描述正在发生的事","She usually walks, but today she is cycling.","她通常走路，但今天正骑车。","一般现在时描述习惯，be 加动词 ing 描述正在进行或暂时的活动。","cycle 去掉结尾不发音的 e 再加 ing。","Look! He ___ now.","is running","runs","Look 和 now 提示眼前正在发生的动作。","描述平时坐公交而此刻在步行。","I usually take the bus, but now I'm walking."),
      L("点餐与礼貌请求","Could I have some water, please?","请给我一些水好吗？","Could I have ...? 用于礼貌索取。water 通常不可数，需要计量时可说 a glass of water。","分角色练习请求与回应。先慢后快，不必照着文字念。","要两杯水，哪种表达最明确？","two glasses of water","two glass of water","数量反映在 glass 的复数上。","向店员要两杯水，再回应。","Could I have two glasses of water? Of course.","s"),
      L("存在与方位","There is a bank next to the station. There are shops across the road.","车站旁有银行。马路对面有商店。","there is 引出单数，there are 引出复数。next to 表示紧邻。","先问路，再复述答案确认位置。","There ___ two cafés.","are","is","后面的名词短语为复数。","问附近有没有银行，再用位置短语回答。","Is there a bank nearby? Yes, it's next to the station."),
    ]],
    ["初级 · 时间与叙事", [
      L("讲昨天的事","Yesterday we went to the beach and played football.","昨天我们去了海边，踢了足球。","过去发生并结束的动作常用一般过去时。go 变为 went，play 加 ed。","提问用 Did you go ...? 动词恢复原形。","Did you ___ home?","go","went","did 表示过去。","用两个过去式写周末活动。","I saw a film and walked home."),
      L("过去的背景与插曲","I was cooking when the phone rang.","电话响时我正在做饭。","was/were 加 ing 交代背景，一般过去时交代插入事件。","ring 的过去式是 rang。读到 when 稍作停顿。","哪件事先开始？","Cooking","The call","电话响时做饭已经在进行。","写一句读书时突然停电。","I was reading when the lights went out.","b"),
      L("计划与临时决定","I'm going to visit Jo tomorrow. I'll call her now.","我打算明天去看乔。我现在就给她打电话。","be going to 常表达已有打算，will 可表达说话当下的决定。","I'll 是 I will 的缩写。两种形式有重叠，注意语境。","哪句最明确表达预先的打算？","I'm going to visit Jo.","Maybe I'll go.","going to 在这里明确表示计划。","说出一项安排，再临时补一个决定。","I'm going to cook tonight. I'll buy some rice now."),
      L("比较与选择","The train is faster than the bus, but the bus is cheaper.","火车比公交快，但公交更便宜。","短形容词常加 er，较长的常用 more。than 引出比较对象。","good、better、best 是不规则变化。","Which is ___ expensive?","more","most than","more expensive 是比较级。","比较两条路线，并说出自己的选择。","Route A is shorter than route B, so I'll take it."),
      old[2],
      L("写一封邀请","Are you free on Saturday? We're having lunch at noon. Let me know by Friday.","你周六有空吗？我们中午聚餐，请周五前回复。","先说明来意，再给时间和行动要求。by 标记最迟时间。","朗读时把问候和时间信息分开，请对方复述日期。","何时应当回复？","By Friday","On Saturday","周六是活动日，周五是回复期限。","写一份带地点和截止时间的邀请。","Hi Jo, can you join us at the lake on Sunday? Please reply by Thursday.","s"),
    ]],
    ["中级 · 从句与篇章", [
      L("经历与持续","I have lived here since 2020. I moved here in May.","我从 2020 年就住在这里，五月搬来的。","have 加过去分词连接过去和现在。明确结束的搬家动作使用过去时。","since 接起点，for 接时长。","I have worked here ___ three years.","for","since","three years 是时间长度。","用 since 和 for 分别写一次。","I've played since May. I've practised for six weeks.","b"),
      L("先发生的过去","By the time we arrived, the train had left.","我们到达时，火车已经开走。","had 加过去分词标出比另一个过去时刻更早的动作。","在纸上画时间轴，先写 left，再写 arrived。","谁先发生？","The train left.","We arrived.","had left 是过去的过去。","写到家时家人已吃完饭。","When I got home, my family had finished dinner.","b"),
      L("定语从句","The guide who helped us speaks three languages.","帮助我们的导游会说三种语言。","who helped us 修饰 guide，整体作主句主语。关系词在从句中作主语，不能直接省掉。","先读主干 The guide speaks three languages，再插入修饰部分。","主句的谓语是？","speaks","helped","helped 位于修饰 guide 的从句中。","用 that 描述昨天买的书。","The book that I bought yesterday is short.","b"),
      L("真实条件与假设","If it rains, we'll stay in. If I had a car, I'd drive.","如果下雨就待在家。假如我有车就开车。","现实可能的未来条件常用 if 加现在时。与当下事实有距离的假设常用过去式配 would。","I'd drive 里的 'd 表示 would。","If I knew, I ___ tell you.","would","will","knew 在这里引出假设。","分别写一个周末计划和一个假设。","If it's warm, I'll swim. If I lived nearby, I'd go daily.","b"),
      L("被动与信息焦点","The bridge was built in 1920. It is inspected yearly.","桥建于 1920 年，每年接受检查。","be 加过去分词突出动作对象。be 表示时态。执行者未知或不重要时可以不写。","build、built、built。把主动句的宾语移到主语位置。","哪个词标记过去？","was","yearly","was 是过去式，yearly 是频率。","把 They repaired the road 改成被动。","The road was repaired.","b"),
      L("转述与间接提问","She asked where I lived. I told her I lived nearby.","她问我住在哪儿。我告诉她我住在附近。","间接问句使用陈述语序。过去的转述语境中，时态常向过去移动。","比较 Where do you live? 和 She asked where I lived。","Could you tell me where ___?","the station is","is the station","嵌入问句使用主语加谓语。","礼貌地询问商店几点开门。","Could you tell me when the shop opens?","b"),
    ]],
    ["中高级 · 证据与表达", [
      L("动词搭配改变意思","I stopped smoking. I stopped to answer a call.","我戒烟了。我停下来接电话。","stop doing 表示停止某活动，stop to do 表示停下原来的事去做另一件事。","用情景记忆搭配。两个结构中的 stop 不宜逐字翻译。","哪句表示暂停工作去喝茶？","I stopped to have tea.","I stopped having tea.","不定式表示目的。","用 remember doing 和 remember to do 对照造句。","I remember locking it. Remember to lock it tonight.","b"),
      L("推测与把握程度","The lights are off. They might have gone home.","灯关了。他们可能已经回家。","might have 加过去分词表示对过去的可能性推测。must have 表示更有把握。","先说观察，再给判断，最后提出另一种解释。","哪句保留更多不确定性？","They might have left.","They must have left.","might 允许更多其他可能。","为没接电话给两个可能原因。","She might have been busy, or she may have missed the call.","b"),
      L("阅读中的指代","The team tested two designs. The cheaper one failed. This delayed the launch.","团队测试两种设计。便宜的那种失败了，导致发布延期。","one 替代 design，This 指前一整件事。按指代关系追踪因果。","把代词替换为完整名词短语，检查逻辑。","What delayed the launch?","A failed test","A lower price alone","叙述把延期与失败连接起来。","不用代词概括结果。","The failure of the cheaper design delayed the launch.","r"),
      L("让步与论证","Although the pilot was small, its results were promising.","尽管试点规模小，结果仍有希望。","although 后接完整分句，despite 后接名词短语或动名词。","promising 表示有希望，并不保证成功。","___ the small sample, we continued.","Despite","Although","后面是名词短语。","先承认局限，再提出下一步。","Despite promising results, we need a larger trial.","b"),
      L("会议中的澄清","Could you clarify what you mean by reliable? Do you mean fewer errors?","你能解释一下可靠的含义吗？是错误更少吗？","先请求说明，再用具体解释试探。把抽象评价换成可观察指标。","跟读后换角色练习，第二轮不用看原句。","哪句在核对理解？","Do you mean fewer errors?","That is wrong.","前者给对方纠正理解的机会。","请对方澄清截止日期。","When you say Friday, do you mean before noon?","s"),
      old[3],
    ]],
    ["进阶 · 精读与独立写作", [
      L("前置与倒装","Only after the audit did we notice the gap.","直到审计之后，我们才发现缺口。","限制性状语 only after ... 前置时，主句使用助动词倒装，实义动词用原形。","先写普通语序，再判断要强调什么。","Only then ___ the error.","did we spot","we spotted","Only then 位于句首，触发倒装。","强调从未见过如此安静的街道。","Never have I seen such a quiet street.","c"),
      L("过去条件与现在结果","If we had saved the file, we would have a copy now.","如果当时保存了文件，现在就有副本。","混合条件句中，过去完成时表达未实现的过去条件，would 加原形表达现在结果。","用 then 和 now 分开标记条件与结果。","结果发生在哪个时间层？","Now","Only in the past","now 锚定如今的状态。","写一次过去选择对今天的影响。","If I'd taken that job, I'd live abroad now.","c"),
      L("分词与逻辑主语","Having checked the figures, Jo signed the report.","核对数字后，乔签了报告。","完成式分词短语表达先行动作，省略的施事应与主句主语相符。","问自己谁核对、谁签字，避免悬垂修饰。","Who checked the figures?","Jo","The report","主句的 Jo 也是核对者。","用分词结构写审阅后发信。","Having reviewed the draft, I sent the email.","c"),
      L("语域与委婉批评","The evidence suggests a link, although the sample may be too small.","证据提示存在联系，但样本可能过小。","suggests 和 may 限定结论强度。关联不能单独证明因果。","用更准确的动词替换无依据的绝对判断。","哪个词更审慎？","suggests","proves","suggests 表达支持但不宣称证明。","将 This proves the policy works 改为谨慎表述。","The results suggest the policy may help in similar settings.","w"),
      L("归纳两份材料","Survey A reports shorter waits. Survey B finds no change outside cities.","调查甲报告等待时间缩短，调查乙发现城市以外没有变化。","比较调查对象和范围，先复述共同问题，再保留差异。","用 whereas 展示对照，避免凭空添加因果。","可以断定哪里都改善了吗？","No","Yes","第二份材料不支持普遍改善。","用一句话概括两份材料。","Survey A reports shorter waits, whereas B finds no change outside cities.","r"),
      L("结课任务 · 提案与答辩","A library stayed open late for a month. Visits rose, but costs doubled.","图书馆延长开放一个月。到访增加，成本翻倍。","写一篇短提案，依次给出判断、证据、反方意见和可检验的下一步。","用一分钟口头陈述，再回答 How would you measure success?","决定是否长期推广前最缺什么？","Benefits relative to cost","A new logo","现有材料没有每次新增到访的成本。","写 120 至 180 词提案，再把核心观点压缩成两句口头回答。","Extend the trial on busy nights only. Compare the cost per extra visit with daytime service before making a permanent change.","w"),
    ]],
  ];
}
