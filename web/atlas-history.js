import { china, world } from "./atlas-chronology.js";
// Introductory reading selections. Each entry links to a public reference.
export const collections = {
  中国史: [
    [-221,"秦统一六国","战国诸国的文字、货币和计量制度存在差异。","秦王政结束列国并立，称始皇帝，推行统一文字、货币与度量衡的政策。","统一标准有助于跨地区行政与交易。","制度颁行与各地实际采用的速度需要分别考察。","大都会艺术博物馆 · 秦汉帝国","https://www.metmuseum.org/exhibitions/listings/2017/age-of-empires/exhibition-galleries","秦始皇","六国","征服"],
    [-138,"张骞出使西域","汉朝寻求与西域建立联系。","汉武帝派遣张骞西行，这次出使成为汉朝与中亚交往的重要节点。","后续往来加深了中原与中亚之间的联系。","丝绸之路包含多条路线，不能把一次出使当作全部交流的起点。","联合国教科文组织 · 世界遗产论文集","https://whc.unesco.org/document/117040#page=13","汉武帝","张骞","派遣"],
    [629,"玄奘西行","唐代的商路和宗教交流为跨地区旅行提供了条件。","玄奘违背唐太宗的出境禁令，从长安出发，前往印度求法。","求法之旅推动佛典与知识的跨地域流动。","宗教交流和国家出境政策并不总是一致。","大都会艺术博物馆 · 唐代的国际交流","https://www.metmuseum.org/it/essays/internationalism-in-the-tang-dynasty-618-906","唐太宗","玄奘","出境禁令与西行"],
    [1405,"郑和下西洋","明廷组织远洋船队，参与印度洋地区的交往。","明成祖支持郑和远航。首航船队抵达爪哇、锡兰和印度西岸，后续航程到达东非。","远航促进了跨海交往与奢侈品交换。","贸易是航行的一部分，不能据此概括全部政治动机。","大都会艺术博物馆 · 永乐时期","https://resources.metmuseum.org/resources/metpublications/pdf/Defining_Yongle_Imperial_Art_in_Early_Fifteenth_Century_China.pdf#page=27","明成祖","郑和","支持远航"],
    [1911,"辛亥革命与政体转变","清廷面临革命运动与地方离心的压力。","1911 年武昌起义后，多省宣布独立。孙中山与袁世凯就共和政体和总统职位进行交涉。","1912 年清帝退位，帝制终结，共和政体的权力安排仍在变化。","政体变化与社会各阶层的实际处境需要分开考察。","美国国务院历史办公室 · 1911 年中国革命","https://history.state.gov/milestones/1899-1913/chinese-rev","孙中山","袁世凯","政治谈判"],
  ],
  世界史: [
    [1200,"欧亚陆路贸易","欧亚内陆原有多条商贸路线。","13 至 14 世纪，蒙古征服使欧亚许多地区处于相互联系的统治体系下。","部分跨区域旅行与商品交换更加便利。","通行便利并不能概括战争对被征服地区的代价。","大都会艺术博物馆 · 贸易与旅行","https://www.metmuseum.org/pt/learn/educators/curriculum-resources/art-of-the-islamic-world/unit-seven/chapter-one/trade-and-travel","蒙古统治者","商旅","跨境通行"],
    [1324,"马里君主的朝觐","马里帝国处于西非贸易网络中，穆萨支持贸易与清真寺建设。","1324 至 1325 年，曼萨·穆萨赴麦加朝觐，途中在开罗散发大量黄金。","黄金集中流入影响了当地金价。","价格波动的规模和持续时间需要更多市场记录佐证。","大都会艺术博物馆 · 西非年表","https://www.metmuseum.org/ru/toah/ht/07/afu","曼萨·穆萨","开罗居民","黄金流入"],
    [1776,"美国独立宣言","北美殖民地面临战争与政治前途的不确定性。","杰斐逊起草宣言，亚当斯和富兰克林参与修改，草案提交大陆会议审议。","宣言为独立主张提供了公开的政治论证。","要区分起草者的意图、集体修订与最终文本。","美国国会图书馆 · 独立宣言的起草","https://www.loc.gov/exhibits/declara/declara3.html","杰斐逊","富兰克林","起草与修订"],
    [1919,"巴黎和会","第一次世界大战后，战胜国需要商定和平条件与战后秩序。","威尔逊等领导人参与和会，法国和英国主张对德国施加强硬条件。","《凡尔赛条约》改变德国的领土和军事安排，并纳入国际联盟盟约。","对条约后果的解释应避免把后来的战争归结为单一原因。","美国国务院历史办公室 · 巴黎和会","https://history.state.gov/milestones/1914-1920/paris-peace","威尔逊","协约国代表","和会谈判"],
    [1945,"联合国成立","第二次世界大战接近结束，各国寻求防止再次爆发世界大战的机制。","50 国代表在旧金山讨论并签署《联合国宪章》。中国、法国、苏联、英国、美国及多数其他签署国完成批准。","宪章于 10 月 24 日生效，联合国正式成立。","组织成立的初衷与此后的实际成效应分别评价。","联合国 · 联合国历史","https://www.un.org/about-us/history-of-the-un","创始成员国","联合国","缔约成立"],
  ],
};

// Compare the nearest starting dates, not an inferred causal connection.
export function nearbyEvents(name, year) {
  const other = name === "中国史" ? "世界史" : "中国史";
  const {notes} = historyBook(other);
  const entries = [...notes.values()];
  const next = entries.findIndex(note => note.year >= year);
  const start = next < 0 ? entries.length - 2 : Math.max(0, Math.min(entries.length - 2, next - 1));
  return entries.slice(start, start + 2).map(note => ({ ...note, collection:other }));
}

export function historyBook(name) {
  const notes = new Map();
  const stages = (name === "中国史" ? china : world)(collections[name]);
  const text = stages.flatMap(([stage,entries]) => entries.map(([year,subject,cause,event,impact,debate,title,url,a,b,relation,period], offset) => {
    const index = notes.size;
    const date = period || (year < 0 ? "公元前" + -year + " 年" : year === 1200 ? "13—14 世纪" : year + " 年");
    const lines = [cause,event,impact,debate];
    const items = ["cause","event","impact","debate"].map((kind,i) => ({
      kind, subject, year, date, detail: lines[i], paragraph: i+1, quote: lines[i],
    }));
    items.push({kind:"relation",subject:a,target:b,detail:relation,paragraph:2,quote:event});
    notes.set(index+1,{collection:name,stage,date,year,number:offset+1,builtin:true,summary:event,items,source:{title,url}});
    return ["# " + date + " · " + subject, ...lines].join("\n");
  })).join("\n");
  return {text,notes};
}

export function importData(raw) {
  const data = JSON.parse(raw);
  const rows = Array.isArray(data) ? data : data?.chapters;
  if (!Array.isArray(rows) || !rows.length || rows.length > 10000) throw Error("JSON 应包含章节数组。");
  return rows.map(row => {
    if (!row || typeof row.title !== "string" || !row.title.trim() || row.title.length > 100 ||
        /[\r\n]/.test(row.title) || typeof row.text !== "string" || !row.text.trim()) {
      throw Error("每条记录需要单行 title 和非空 text 正文。");
    }
    return "# " + row.title.trim() + "\n" + row.text;
  }).join("\n");
}
