// Dialogue cues can also follow nouns ("小说"), commands ("你听我说")
// or a narrator's description. Apply the same guard before counting repeats
// and when restoring old AI claims. An explicit cast always takes precedence.
const commonWords = new Set((
  "布尔什维克 孟什维克 共产党 红军 白匪 敌人 群众 人们 小说 任务 故事 正文 作者 读者 人物 章节 先生 女士 小姐 小心 小时 小声 白天 突然 于是 向前 后来 高兴 何时 什么 " +
  "小镇 小路 小屋 小雨 小朋友 小伙子 小孩 小麦 小宝贝 马上 周围 黄色 白的 白发 白军 白费劲 胡子 高额头 蓝眼睛 " +
  "小组 小城 小市民 小山包 马刀 马匹 马鞍 严肃 严厉 严峻 严寒 高大 冷冰冰 宁静 林中 田野 小苹果 小弟弟 小姑娘 " +
  "卫兵 营长 林务官 石匠 莫斯科 不用 不知道 这个 那个 这么 怎么 一面 可以 这里 那里 这样 那样 但是 只是 已经 现在 " +
  "一定 有些 还有 就是 没有 不能 还是 别人 许多 许多人 自己 大家 有人 有时 一起 然后 可是 可能 从前 眼前 一切 " +
  "声音 问题 事情 时间 时候 地方 心里 朋友 父亲 母亲 哥哥 姐姐 弟弟 妹妹 儿子 女儿 老师 学生 士兵 工人 同志"
).split(" "));
// Exclude grammatical fragments even if the word immediately before a
// dialogue verb starts with a common surname. Keep this independent of counts.
const fragment = /(?:[我你他她它您们]|(?:^|.)第[一二三四五六七八九十\d]|^也就|^(?:这|那|对|问|让|跟|把|和|而|被|在|给|从|不让|回答|听到|看见|指着|望着|想到|只好|接着|连忙|突然|于是|尤其|许多|任凭|白[吃喝]|女招待)|[的着了]|(?:低声|高声|大声|轻声|小声|没有|已经|正在|忽然|突然|继续|只能|顺便|顺路|听人|周围|四周|门口|生活|怎么)|[地得又也就才在还对向上下去住拴]$)/u;
const description = /(?:[屋房室院城村镇店站林山楼车街门园路桥巷学校河湖][里内外中旁边]|额头|眉毛|眼睛|双眼|头发|鼻子|脸庞|嘴唇|手臂|肩膀|后背|胡须|衣服|外套|手套|帽子|皮鞋|长靴|大衣|头顶|身边|前面|后面|时候|地方|房间|道路|东西|工作|事情|事件|问题|办法|情况|声音|样子|心情|情形|孩子|姑娘|同志|士兵|工人|老师|学生|父亲|母亲|哥哥|弟弟|姐姐|妹妹|儿子|女儿)$/u;
export function plausibleName(name) {
  if (!name || commonWords.has(name)) return false;
  if (/[^\u4e00-\u9fff]/u.test(name)) return true;
  return !fragment.test(name) && !description.test(name) && !/^(.)\1$/.test(name);
}