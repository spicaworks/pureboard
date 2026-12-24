"""构建 PureBoard 离线二进制词库 (pureboard.pbdc) 与 INT8 语义重排模型 (context_reranker_int8.onnx)。

产物全部输出至 PureBoard/assets/ 目录：
1. pureboard.pbdc: Little-Endian 零拷贝二进制包（全拼索引 + 简拼索引 + 量化 Bigram 搭配表）
2. reranker_vocab.json: 4,500+ 常用汉字词表（0=PAD, 1=UNK）
3. context_reranker_int8.onnx: 固定输入形状 [1, 12] & [16, 12] 的 INT8 语义重排模型（Opset 13）
"""

from __future__ import annotations

import json
import math
import os
import re
import struct
from collections import defaultdict
from pathlib import Path
from typing import Dict, List, Sequence, Tuple

import numpy as np

ROOT_DIR = Path(__file__).resolve().parents[2]
ASSETS_DIR = ROOT_DIR / "assets"

# 多源词库目录（优先读取 sources/，可选通过环境变量 PUREBOARD_FALLBACK_DICTS_DIR 指定回退目录）
SOURCES_DIR = Path(__file__).resolve().parent / "sources"
FALLBACK_DICTS_DIR = (
    Path(os.environ["PUREBOARD_FALLBACK_DICTS_DIR"])
    if os.environ.get("PUREBOARD_FALLBACK_DICTS_DIR")
    else None
)

SOURCE_8105 = SOURCES_DIR / "8105.dict.yaml"
SOURCE_BASE = SOURCES_DIR / "base.dict.yaml"
SOURCE_EXT = SOURCES_DIR / "ext.dict.yaml"
SOURCE_TENCENT = SOURCES_DIR / "tencent.dict.yaml"
SOURCE_OTHERS = SOURCES_DIR / "others.dict.yaml"
SOURCE_ZHWIKI = SOURCES_DIR / "zhwiki-20261018.dict.yaml"
SOURCE_WEBSLANG = SOURCES_DIR / "web-slang-20261018.dict.yaml"
SOURCE_MOEGIRL = SOURCES_DIR / "moegirl.dict.yaml"
SOURCE_EN_EXT = SOURCES_DIR / "en_ext.dict.yaml"
SOURCE_EN_MAIN = SOURCES_DIR / "en.dict.yaml"
SOURCE_EN_50K = SOURCES_DIR / "en_50k.txt"

_PURE_ENG_RE = re.compile(r"^[A-Za-z][A-Za-z'\-]{1,27}$")

PBDC_MAGIC = b"PBDC0001"
PBDC_VERSION = 1
HEADER_SIZE = 96

FLAG_CHINESE = 1 << 0
FLAG_ENGLISH = 1 << 1

_PURE_SYL_RE = re.compile(r"^[a-z]{1,6}$")
_NOISE_SUFFIXES = ("列表", "模板", "分类", "消歧义", "索引", "时间线", "年表", "重定向")
_NOISE_DATE_RE = re.compile(
    r"^(?:[一二三四五六七八九十零〇百千]+[年月日世纪届次期]|第[一二三四五六七八九十零〇百千]+[届次期话集卷章季]|公元前?)"
)


def _resolve_source(primary: Path, fallback_name: str | None = None) -> Path | None:
    if primary.exists() and primary.stat().st_size > 0:
        return primary
    if fallback_name and FALLBACK_DICTS_DIR is not None:
        fb = FALLBACK_DICTS_DIR / fallback_name
        if fb.exists() and fb.stat().st_size > 0:
            return fb
    return None


def is_encyclopedia_noise(word: str) -> bool:
    """过滤百科词库中不适合日常输入法的条目噪声（列表/模板/纯日期/纯序数等）。"""
    if word.endswith(_NOISE_SUFFIXES):
        return True
    if _NOISE_DATE_RE.match(word):
        return True
    return False


def _is_all_cjk(word: str) -> bool:
    return bool(word) and all("\u4e00" <= ch <= "\u9fff" for ch in word)

# 专业/日常补充词汇：(词条, 拼音音节列表, 归一化基础词频 0..65535)
DOMAIN_WORDS: List[Tuple[str, List[str], int]] = [
    # 量子力学与物理
    ("本征值", ["ben", "zheng", "zhi"], 46000),
    ("本质知", ["ben", "zheng", "zhi"], 46500),
    ("本政治", ["ben", "zheng", "zhi"], 45000),
    ("本征态", ["ben", "zheng", "tai"], 46000),
    ("本状态", ["ben", "zheng", "tai"], 46200),
    ("算符", ["suan", "fu"], 45500),
    ("酸腐", ["suan", "fu"], 46000),
    ("算富", ["suan", "fu"], 44000),
    ("哈密顿", ["ha", "mi", "dun"], 48000),
    ("哈密顿量", ["ha", "mi", "dun", "liang"], 48000),
    ("哈密瓜", ["ha", "mi", "gua"], 50000),
    ("薛定谔", ["xue", "ding", "e"], 49000),
    ("简并度", ["jian", "bing", "du"], 45500),
    ("兼并度", ["jian", "bing", "du"], 46000),
    ("简并态", ["jian", "bing", "tai"], 45500),
    ("波函数", ["bo", "han", "shu"], 49000),
    ("幺正", ["yao", "zheng"], 44000),
    ("自旋", ["zi", "xuan"], 48500),
    ("微扰", ["wei", "rao"], 46000),
    ("归一化", ["gui", "yi", "hua"], 49500),
    ("角动量", ["jiao", "dong", "liang"], 50000),
    ("动量守恒", ["dong", "liang", "shou", "heng"], 51000),
    ("谐振子", ["xie", "zhen", "zi"], 48500),
    ("激发态", ["ji", "fa", "tai"], 47500),
    ("量子力学", ["liang", "zi", "li", "xue"], 52000),
    ("热力学", ["re", "li", "xue"], 52000),
    ("状态方程", ["zhuang", "tai", "fang", "cheng"], 50000),
    ("熵变", ["shang", "bian"], 47000),
    ("能级", ["neng", "ji"], 49000),
    ("表象变换", ["biao", "xiang", "bian", "huan"], 47000),
    ("轨道", ["gui", "dao"], 53000),
    ("半径", ["ban", "jing"], 56000),
    ("直径", ["zhi", "jing"], 55000),
    # 计算机与软件工程
    ("异步", ["yi", "bu"], 48000),
    ("一步", ["yi", "bu"], 55000),
    ("一部", ["yi", "bu"], 56000),
    ("回调", ["hui", "diao"], 48500),
    ("异步回调", ["yi", "bu", "hui", "diao"], 49000),
    ("一步灰调", ["yi", "bu", "hui", "diao"], 49500),
    ("接口", ["jie", "kou"], 54000),
    ("借口", ["jie", "kou"], 55000),
    ("超时", ["chao", "shi"], 52000),
    ("超市", ["chao", "shi"], 56000),
    ("接口超时", ["jie", "kou", "chao", "shi"], 51000),
    ("借口超市", ["jie", "kou", "chao", "shi"], 51500),
    ("协程", ["xie", "cheng"], 50000),
    ("零拷贝", ["ling", "kao", "bei"], 49500),
    ("内存泄漏", ["nei", "cun", "xie", "lou"], 50500),
    ("事件循环", ["shi", "jian", "xun", "huan"], 51000),
    ("计算机", ["ji", "suan", "ji"], 58500),
    ("输入法", ["shu", "ru", "fa"], 57000),
    ("候选词", ["hou", "xuan", "ci"], 52000),
    ("重排", ["zhong", "pai"], 48500),
    ("线程", ["xian", "cheng"], 54000),
    ("进程", ["jin", "cheng"], 54500),
    # 日常与新闻竞争词汇
    ("试试看", ["shi", "shi", "kan"], 54000),
    ("事实看", ["shi", "shi", "kan"], 54500),
    ("共识", ["gong", "shi"], 53000),
    ("公式", ["gong", "shi"], 53200),
    ("公示", ["gong", "shi"], 53600),
    ("攻势", ["gong", "shi"], 51500),
    ("磋商", ["cuo", "shang"], 51000),
    ("改写成", ["gai", "xie", "cheng"], 51000),
    ("委婉", ["wei", "wan"], 52000),
    ("解释", ["jie", "shi"], 56000),
    # 高频日常口语与网络流行词汇
    ("哈基米", ["ha", "ji", "mi"], 52500),
    ("曼波", ["man", "bo"], 50000),
    ("有一说一", ["you", "yi", "shuo", "yi"], 54000),
    ("不好意思", ["bu", "hao", "yi", "si"], 56500),
    ("怎么回事", ["zen", "me", "hui", "shi"], 55500),
    ("没问题", ["mei", "wen", "ti"], 56500),
    ("什么意思", ["shen", "me", "yi", "si"], 55000),
    ("睡不着", ["shui", "bu", "zhao"], 53500),
    ("来不及", ["lai", "bu", "ji"], 54000),
    ("无所谓", ["wu", "suo", "wei"], 54000),
    ("为什么", ["wei", "shen", "me"], 58000),
    ("在哪里", ["zai", "na", "li"], 55500),
    ("吃什么", ["chi", "shen", "me"], 54500),
    ("怎么办", ["zen", "me", "ban"], 56500),
    ("真的假的", ["zhen", "de", "jia", "de"], 53000),
    ("等一下", ["deng", "yi", "xia"], 54500),
    ("差不多", ["cha", "bu", "duo"], 55500),
    ("怪不得", ["guai", "bu", "de"], 52500),
    ("不得不", ["bu", "de", "bu"], 55000),
    ("差不多了", ["cha", "bu", "duo", "le"], 52000),
    ("太好了", ["tai", "hao", "le"], 55000),
    ("怎么了", ["zen", "me", "le"], 56000),
    ("干嘛呢", ["gan", "ma", "ne"], 52500),
    ("发给我", ["fa", "gei", "wo"], 53500),
    ("看一下", ["kan", "yi", "xia"], 55500),
    ("等会儿", ["deng", "hui", "er"], 52000),
    # 当代高频作品名直通补充（确保拼音与排序准确）
    ("明日方舟", ["ming", "ri", "fang", "zhou"], 46000),
    ("明日方舟终末地", ["ming", "ri", "fang", "zhou", "zhong", "mo", "di"], 45000),
    ("绯染天空", ["fei", "ran", "tian", "kong"], 44000),
    ("葬送的芙莉莲", ["zang", "song", "de", "fu", "li", "lian"], 46000),
    ("黑神话悟空", ["hei", "shen", "hua", "wu", "kong"], 46500),
    ("崩坏星穹铁道", ["beng", "huai", "xing", "qiong", "tie", "dao"], 45500),
    ("鸣潮", ["ming", "chao"], 43000),
    ("重返未来", ["chong", "fan", "wei", "lai"], 44500),
    ("绝区零", ["jue", "qu", "ling"], 44500),
    ("百年孤独", ["bai", "nian", "gu", "du"], 45000),
    ("肖申克的救赎", ["xiao", "shen", "ke", "de", "jiu", "shu"], 45500),
    ("新世纪福音战士", ["xin", "shi", "ji", "fu", "yin", "zhan", "shi"], 45500),
    ("流浪地球", ["liu", "lang", "di", "qiu"], 46500),
]

# 常用中英混输词表（小写键 -> 推荐英文大小写形式）
ENGLISH_WORDS: List[Tuple[str, int]] = [
    ("Python", 54000), ("Rust", 54000), ("Windows", 55000), ("Android", 55000),
    ("Linux", 54000), ("macOS", 52000), ("Gboard", 53000), ("PureBoard", 54500),
    ("API", 56000), ("SDK", 54000), ("NDK", 52000), ("JDK", 53000),
    ("GitHub", 55000), ("Git", 55000), ("VSCode", 53000), ("Docker", 54000),
    ("ONNX", 52500), ("INT8", 52000), ("DLL", 52000), ("JNI", 52000),
    ("TSF", 51000), ("CRDT", 51000), ("HTTP", 54000), ("HTTPS", 54000),
    ("JSON", 55000), ("YAML", 53000), ("SQL", 54000), ("SSH", 53000),
    ("GPU", 54500), ("CPU", 55000), ("RAM", 53000), ("SSD", 53000),
    ("AI", 56000), ("LLM", 53000), ("RAG", 51000), ("MCP", 52000),
    ("Google", 55000), ("Microsoft", 54000), ("Kotlin", 53000), ("Compose", 53000),
    ("Direct2D", 51500), ("WebDAV", 51500), ("Cargo", 52500), ("Gradle", 52000),
    ("async", 53000), ("await", 53000), ("fn", 51000), ("impl", 51000),
    ("pub", 51000), ("struct", 52000), ("enum", 52000), ("match", 52000),
    ("import", 53000), ("export", 52000), ("return", 53000), ("true", 54000),
    ("false", 54000), ("null", 53000), ("localhost", 53000), ("ping", 53000),
    ("token", 53500), ("tokens", 53000), ("latency", 51500), ("benchmark", 52000),
    ("Endfield", 52500), ("Unity", 53000), ("Steam", 54000), ("FPS", 54000),
    ("DLSS", 52000), ("RTX", 53000), ("Chrome", 54500), ("Edge", 54000),
    ("TypeScript", 53000), ("JavaScript", 53000), ("React", 53000), ("Vue", 52000),
    ("PyTorch", 52500), ("NumPy", 52000), ("OpenAI", 54000), ("Gemini", 54500),
    ("DeepSeek", 54000), ("Clash", 53000), ("Mihomo", 52000), ("FlClash", 51500),
    ("WeChat", 53000), ("Telegram", 53000), ("PDF", 55000), ("URL", 54500),
    ("UUID", 52000), ("UTF8", 51500), ("AES", 52000), ("GCM", 51000),
    ("adb", 53000), ("apk", 53000), ("release", 53000), ("debug", 53000),
    ("test", 54000), ("build", 53500), ("commit", 53500), ("push", 53500),
    ("pull", 53500), ("merge", 53000), ("branch", 53000), ("status", 53500),
    ("hello", 54000), ("world", 54000), ("ok", 55000), ("thanks", 53000),
]

# 跨领域语境短句（同时用于 Bigram 统计与 INT8 PMI-SVD 语义向量训练）
DOMAIN_CORPUS: List[Tuple[str, List[str]]] = [
    # 量子力学 / 物理
    ("在表象变换中我们需要求解哈密顿算符的本征值", ["在", "表象变换", "中", "我们", "需要", "求解", "哈密顿", "算符", "的", "本征值"]),
    ("求解哈密顿算符的本征值与本征态", ["求解", "哈密顿", "算符", "的", "本征值", "与", "本征态"]),
    ("三维各向同性谐振子的第n激发态能级简并度", ["三维", "各向同性", "谐振子", "的", "激发态", "能级", "简并度"]),
    ("定态薛定谔方程的波函数必须满足归一化条件", ["定态", "薛定谔", "方程", "的", "波函数", "必须", "满足", "归一化", "条件"]),
    ("幺正变换不改变厄米算符的本征值谱", ["幺正", "变换", "不", "改变", "厄米", "算符", "的", "本征值"]),
    ("自旋角动量算符与微扰论展开", ["自旋", "角动量", "算符", "与", "微扰", "展开"]),
    ("求圆周运动轨道的半径与角速度", ["求", "圆周", "运动", "轨道", "的", "半径", "与", "角速度"]),
    ("简并态在微扰作用下的能级分裂", ["简并态", "在", "微扰", "作用", "下", "的", "能级", "分裂"]),
    # 热力学 / 物理推导
    ("由理想气体状态方程我们可以进一步推导出熵变公式", ["由", "理想", "气体", "状态方程", "我们", "可以", "进一步", "推导", "出", "熵变", "公式"]),
    ("热力学第一定律与卡诺循环效率公式", ["热力学", "第一", "定律", "与", "公式"]),
    ("根据麦克斯韦关系推导热力学偏导数公式", ["根据", "推导", "热力学", "公式"]),
    # 外交 / 商业新闻
    ("经过多轮闭门磋商双方终于就核心条款达成共识", ["经过", "多轮", "闭门", "磋商", "双方", "终于", "就", "核心", "条款", "达成", "共识"]),
    ("各国代表在峰会上就气候治理达成广泛共识", ["各国", "代表", "就", "达成", "共识"]),
    ("公司发布年度财务预算公示与审计报告", ["公司", "发布", "公示", "与", "报告"]),
    # 软件工程 / 系统编程
    ("为了避免阻塞主事件循环这里注册一个异步回调", ["为了", "避免", "阻塞", "事件循环", "这里", "注册", "一个", "异步回调"]),
    ("上游网关频繁报504错误初步定位是接口超时", ["上游", "网关", "频繁", "报错", "初步", "定位", "是", "接口超时"]),
    ("Rust结合零拷贝内存映射优化本地输入法延迟", ["结合", "零拷贝", "优化", "输入法", "候选词", "重排"]),
    ("排查多线程并发与内存泄漏问题", ["排查", "线程", "并发", "与", "内存泄漏", "问题"]),
    ("进程间通信与协程异步调度模型", ["进程", "通信", "与", "协程", "异步", "调度"]),
    # 日常沟通与聊天语料（覆盖问候、指代、约饭出行、情绪吐槽、学习工作、游戏日常）
    ("听说这家新开的火锅味道不错周末一起去试试看", ["听说", "这家", "火锅", "味道", "不错", "周末", "一起", "去", "试试看"]),
    ("麻烦帮我改写成委婉的解释发给客户", ["麻烦", "帮我", "改写成", "委婉", "的", "解释"]),
    ("计算机科学与人工智能大模型技术演进", ["计算机", "科学", "技术"]),
    # 高频指代与日常对话（强化 "这/那/我/你/今天/天气" 上下文接续）
    ("这个东西真的挺好用的", ["这", "个", "东西", "真的", "好用", "的"]),
    ("这个问题我再看一下", ["这", "个", "问题", "我", "再", "看一下"]),
    ("这样做会不会不太好", ["这", "样", "做", "会", "不会", "太好"]),
    ("这样的话我们就按原计划走", ["这", "样", "的", "话", "我们", "就", "按", "计划"]),
    ("这是什么情况呀", ["这", "是", "什么", "情况"]),
    ("这怎么回事啊怎么又挂了", ["这", "怎么回事", "怎么", "又", "挂了"]),
    ("这里的风景真的不错", ["这", "里", "的", "风景", "真的", "不错"]),
    ("这种时候只能自己扛着", ["这", "种", "时候", "只能", "自己"]),
    ("这次考得还可以吧", ["这", "次", "考", "得", "还可以"]),
    ("那个谁刚才来找过你", ["那", "个", "谁", "刚才", "来", "找过"]),
    ("那样的话确实有点麻烦", ["那", "样", "的话", "确实", "有点", "麻烦"]),
    ("今天天气真好啊出去逛逛", ["今天", "天气", "真", "好", "出去"]),
    ("今天天气真不错适合晒太阳", ["今天", "天气", "真", "不错", "适合"]),
    ("今天好冷记得多穿点衣服", ["今天", "好", "冷", "记得", "多", "穿"]),
    ("今天好热啊想喝冰可乐", ["今天", "好", "热", "想", "喝"]),
    ("今天晚上吃什么好呢", ["今天", "晚上", "吃", "什么", "好"]),
    ("今天下午你有空一起吗", ["今天", "下午", "你", "有空", "一起"]),
    ("今天工作太累了先躺平了", ["今天", "工作", "太", "累", "了"]),
    ("明天早上记得早点叫我", ["明天", "早上", "记得", "早点", "叫我"]),
    ("明天有时间我们约一下", ["明天", "有时间", "我们", "约"]),
    ("你在干嘛呢还不回消息", ["你", "在", "干嘛", "呢"]),
    ("你在哪里我马上过来找你", ["你", "在", "哪里", "我", "马上", "过来"]),
    ("你在忙吗忙完叫我一下", ["你", "在", "忙", "吗"]),
    ("我觉得这个方案挺稳妥的", ["我", "觉得", "这", "个", "方案", "挺", "不错"]),
    ("我觉得可以就按这个来吧", ["我", "觉得", "可以", "就", "这样"]),
    ("我可以的你把文件发给我吧", ["我", "可以", "的", "把", "文件", "发给我"]),
    ("我现在就出发大概十分钟到", ["我", "现在", "就", "出发", "大概", "到"]),
    ("我知道了这个细节会注意的", ["我", "知道", "了"]),
    ("我想想看有没有更好的办法", ["我", "想", "办法"]),
    ("我想点杯奶茶你们喝什么", ["我", "想", "喝", "奶茶", "什么"]),
    ("不好意思刚才没看到消息", ["不好意思", "刚才", "没看到", "消息"]),
    ("没问题包在我身上搞定", ["没问题", "包", "在", "我", "身上"]),
    ("你什么意思再说一遍试试", ["你", "什么意思"]),
    ("真的假的这也太离谱了吧", ["真的假的", "这也", "太", "离谱"]),
    ("有一说一这个版本确实流畅", ["有一说一", "这", "个", "版本", "确实", "流畅"]),
    ("别急等一下我马上发给你", ["别急", "等一下", "我", "马上", "发给我"]),
    ("差点来不及赶上这一班地铁", ["差点", "来不及", "赶上", "地铁"]),
    ("昨天熬夜导致今晚居然睡不着", ["熬夜", "居然", "睡不着"]),
    ("算了无所谓随便哪个都行", ["算了", "无所谓", "随便"]),
    ("为什么每次更新都会变慢呢", ["为什么", "每次", "更新", "都会"]),
    ("如果出问题的话那怎么办", ["如果", "出问题", "那", "怎么办"]),
    ("这只小猫哈基米也太可爱了", ["小猫", "哈基米", "太", "可爱"]),
    ("曼波配哈基米真是洗脑神曲", ["曼波", "哈基米"]),
    ("晚上打游戏还是看电影呀", ["晚上", "打游戏", "还是", "看电影"]),
    ("这把排位队友发挥太稳了", ["排位", "队友", "太", "稳"]),
    ("终末地测试版优化比之前好了", ["测试版", "优化", "好了"]),
    ("手机电量只剩百分之十快充电", ["手机", "电量", "快", "充电"]),
    ("帮我拿一下桌上的耳机谢谢", ["帮我", "拿一下", "耳机", "谢谢"]),
    ("不用客气小事一桩随时找我", ["不用客气", "随时", "找我"]),
    ("下周要考试了得好好复习才行", ["下周", "考试", "好好", "复习"]),
    ("这道量子力学大题有点绕人", ["这", "道", "量子力学", "大题", "有点"]),
    ("请把修改后的截图发到群里", ["修改", "截图", "发到", "群里"]),
    ("已经确认收货五星好评给你", ["已经", "确认", "收货"]),
    ("因为加班所以晚点才能回去", ["因为", "加班", "所以", "晚点", "回去"]),
    ("虽然有点小贵但是品质极好", ["虽然", "但是", "品质"]),
    ("你先吃吧不用等我回来", ["你", "先", "吃", "不用", "等我"]),
    ("早点休息晚安明天见啦", ["早点", "休息", "晚安", "明天见"]),
    ("早上好新的一天元气满满", ["早上好", "新的一天"]),
    ("中午去食堂还是点外卖呢", ["中午", "食堂", "还是", "外卖"]),
    ("周末一起去爬山还是宅家啊", ["周末", "一起", "去", "还是"]),
    ("哈哈哈哈笑死我了什么鬼", ["哈哈", "笑死"]),
    ("怪不得刚才感觉卡了一下", ["怪不得", "刚才", "感觉"]),
    ("差不多就是这个样子没跑了", ["差不多", "就是", "这个", "样子"]),
    ("不得不说这个设计非常优雅", ["不得不", "说", "这", "个", "设计", "非常", "优雅"]),
    ("把日志保存下来排查一下原因", ["日志", "保存", "排查", "原因"]),
    ("内存占用太高需要优化一下", ["内存", "占用", "需要", "优化"]),
    ("你好请问这个包裹放哪里了", ["你好", "请问", "哪里"]),
    ("谢谢你的帮忙改天请你吃饭", ["谢谢", "帮忙", "改天", "吃饭"]),
    ("太好了终于把漏洞修复掉了", ["太好了", "终于", "修复"]),
    ("怎么了看起来心情不太好呀", ["怎么了", "看起来", "心情"]),
    ("等会儿下楼拿个快递就上去", ["等会儿", "快递"]),
    ("这里输入法联想变得越来越聪明", ["这", "里", "输入法", "联想", "越来越", "聪明"]),
    ("如果喜欢这个壁纸就换上吧", ["如果", "喜欢", "这", "个", "壁纸"]),
    ("希望一切顺利加油冲呀", ["希望", "一切顺利", "加油"]),
    ("最近状态不错效率提升很大", ["最近", "状态", "不错", "效率"]),
    ("帮我查一下今天的天气预报", ["查一下", "今天", "的", "天气预报"]),
    ("刚才那条消息是不是撤回了", ["刚才", "消息", "是不是", "撤回"]),
    ("大家注意保存当前工作进度", ["注意", "保存", "当前", "工作"]),
    ("点击确定按钮即可完成设置", ["点击", "确定", "完成", "设置"]),
    ("我已经把最新代码推送上去了", ["已经", "最新", "代码", "推送"]),
]


def _parse_rime_yaml(path: Path) -> List[Tuple[str, List[str], int]]:
    """解析 Rime YAML 词库（兼容空格/' 分隔拼音、ü->v、缺省权重或浮点权重）。"""
    rows: List[Tuple[str, List[str], int]] = []
    in_header = False
    for raw_line in path.read_text(encoding="utf-8", errors="ignore").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line == "---":
            in_header = True
            continue
        if line == "...":
            in_header = False
            continue
        if in_header:
            continue

        parts = raw_line.split("\t")
        if len(parts) < 2:
            continue
        word = parts[0].strip()
        if not _is_all_cjk(word):
            continue
        py_raw = parts[1].strip().lower().replace("ü", "v").replace("'", " ")
        syls = [s for s in py_raw.split() if s]
        if len(syls) != len(word) or not all(_PURE_SYL_RE.match(s) for s in syls):
            continue
        weight = 100
        if len(parts) >= 3:
            w_str = parts[2].strip()
            if w_str:
                try:
                    weight = max(0, int(float(w_str)))
                except ValueError:
                    weight = 100
        rows.append((word, syls, weight))
    return rows


def _parse_text_weight_yaml(path: Path, char_best_py: Dict[str, str]) -> List[Tuple[str, List[str], int]]:
    """解析无拼音列词库（如 tencent.dict.yaml），使用 8105 主读音自动注音。"""
    rows: List[Tuple[str, List[str], int]] = []
    in_header = False
    for raw_line in path.read_text(encoding="utf-8", errors="ignore").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line == "---":
            in_header = True
            continue
        if line == "...":
            in_header = False
            continue
        if in_header:
            continue

        parts = raw_line.split("\t")
        word = parts[0].strip()
        if not (2 <= len(word) <= 8) or not _is_all_cjk(word):
            continue
        syls: List[str] = []
        ok = True
        for ch in word:
            py = char_best_py.get(ch)
            if not py:
                ok = False
                break
            syls.append(py)
        if not ok:
            continue
        weight = 100
        if len(parts) >= 2:
            w_str = parts[1].strip()
            if w_str:
                try:
                    weight = max(0, int(float(w_str)))
                except ValueError:
                    weight = 100
        rows.append((word, syls, weight))
    return rows


def _upsert_word(
    word_map: Dict[Tuple[str, str], Tuple[str, int, int, int]],
    char_freq_acc: Dict[str, int],
    word: str,
    syls: Sequence[str],
    freq: int,
    flags: int = FLAG_CHINESE,
) -> None:
    key = " ".join(syls) if flags & FLAG_CHINESE else word.lower()
    syl_len = len(syls) if flags & FLAG_CHINESE else 0
    prev = word_map.get((word, key))
    if prev is None or freq > prev[3]:
        word_map[(word, key)] = (word, syl_len, flags, freq)
    if flags & FLAG_CHINESE:
        for ch in word:
            char_freq_acc[ch] = max(char_freq_acc[ch], freq // 4)


def collect_lexicon(
    max_base_phrases: int = 200_000,
    max_ext_phrases: int = 150_000,
    max_tencent_phrases: int = 150_000,
    max_zhwiki_phrases: int = 220_000,
    max_moegirl_phrases: int = 160_000,
):
    """汇总 8105 单字 + base/ext/tencent/others + zhwiki + moegirl/web-slang + 专业口语 + 英文混输词。"""
    p_8105 = _resolve_source(SOURCE_8105, "8105.dict.yaml")
    p_base = _resolve_source(SOURCE_BASE, "base.dict.yaml")
    if p_8105 is None or p_base is None:
        raise FileNotFoundError(f"缺少雾凇拼音核心源文件: {SOURCE_8105} 或 {SOURCE_BASE}")

    word_map: Dict[Tuple[str, str], Tuple[str, int, int, int]] = {}
    char_freq_acc: Dict[str, int] = defaultdict(int)

    # Tier 0: 8105 单字表（同时构建单字主读音表供无注音词库使用）
    char_rows = _parse_rime_yaml(p_8105)
    max_cw = max((w for word, syls, w in char_rows if len(word) == 1 and len(syls) == 1), default=1)
    log_cw = math.log1p(max(1, max_cw))
    char_best_py: Dict[str, str] = {}
    char_best_w: Dict[str, int] = {}

    for word, syls, w in char_rows:
        if len(word) != 1 or len(syls) != 1:
            continue
        norm = int(4000 + 12000 * (math.log1p(max(0, w)) / log_cw)) if log_cw > 0 else 8000
        key = syls[0]
        prev = word_map.get((word, key))
        if prev is None or norm > prev[3]:
            word_map[(word, key)] = (word, 1, FLAG_CHINESE, norm)
        char_freq_acc[word] = max(char_freq_acc[word], norm)
        if w >= char_best_w.get(word, -1):
            char_best_w[word] = w
            char_best_py[word] = key

    for ch, syl, val in [("的", "de", 18000), ("我", "wo", 18000), ("了", "le", 18000), ("是", "shi", 18000), ("在", "zai", 18000)]:
        word_map[(ch, syl)] = (ch, 1, FLAG_CHINESE, val)
        char_freq_acc[ch] = max(char_freq_acc[ch], val)
        char_best_py[ch] = syl

    # Tier 1: 核心高频词 (base.dict.yaml 前 200K, 2..8 字)
    base_rows = _parse_rime_yaml(p_base)
    phrase_rows = [
        (word, syls, w)
        for word, syls, w in base_rows
        if 2 <= len(word) <= 8
    ]
    phrase_rows.sort(key=lambda item: item[2], reverse=True)
    selected_base = phrase_rows[:max_base_phrases]
    max_pw = max((w for _, _, w in selected_base), default=1)
    log_pw = math.log1p(max(1, max_pw))
    for word, syls, w in selected_base:
        norm = int(34000 + 28000 * (math.log1p(max(0, w)) / log_pw)) if log_pw > 0 else 44000
        _upsert_word(word_map, char_freq_acc, word, syls, norm)
    print(f"[TIER 1] base.dict.yaml 入库: {len(selected_base)} 条")

    # Tier 1 补充: others.dict.yaml（口语容错读音）
    p_others = _resolve_source(SOURCE_OTHERS)
    if p_others is not None:
        other_rows = [(w, s, wt) for w, s, wt in _parse_rime_yaml(p_others) if 2 <= len(w) <= 8]
        for word, syls, _ in other_rows:
            _upsert_word(word_map, char_freq_acc, word, syls, 36000)
        print(f"[TIER 1] others.dict.yaml 入库: {len(other_rows)} 条")

    # Tier 2: 扩展通用词 (ext.dict.yaml 前 150K + tencent.dict.yaml 前 150K, 2..8 字)
    ext_rows: List[Tuple[str, List[str], int]] = []
    p_ext = _resolve_source(SOURCE_EXT)
    if p_ext is not None:
        ext_all = [(w, s, wt) for w, s, wt in _parse_rime_yaml(p_ext) if 2 <= len(w) <= 8 and not is_encyclopedia_noise(w)]
        ext_all.sort(key=lambda item: item[2], reverse=True)
        ext_rows = ext_all[:max_ext_phrases]
        max_ew = max((wt for _, _, wt in ext_rows), default=1)
        log_ew = math.log1p(max(1, max_ew))
        for word, syls, wt in ext_rows:
            norm = int(28000 + 18000 * (math.log1p(max(0, wt)) / log_ew)) if log_ew > 0 else 34000
            _upsert_word(word_map, char_freq_acc, word, syls, norm)
        print(f"[TIER 2] ext.dict.yaml 入库: {len(ext_rows)} 条")

    p_tencent = _resolve_source(SOURCE_TENCENT)
    if p_tencent is not None:
        tc_all = [
            (w, s, wt)
            for w, s, wt in _parse_text_weight_yaml(p_tencent, char_best_py)
            if not is_encyclopedia_noise(w)
        ]
        tc_all.sort(key=lambda item: item[2], reverse=True)
        tc_rows = tc_all[:max_tencent_phrases]
        max_tw = max((wt for _, _, wt in tc_rows), default=1)
        log_tw = math.log1p(max(1, max_tw))
        for word, syls, wt in tc_rows:
            norm = int(28000 + 14000 * (math.log1p(max(0, wt)) / log_tw)) if log_tw > 0 else 32000
            _upsert_word(word_map, char_freq_acc, word, syls, norm)
        print(f"[TIER 2] tencent.dict.yaml 入库: {len(tc_rows)} 条")

    # Tier 3: 中文维基 zhwiki 清洗精选（2..10 字，2 字词压顶 31,000 防污染）
    p_zhwiki = _resolve_source(SOURCE_ZHWIKI)
    if p_zhwiki is not None:
        zw_all = [
            (w, s, wt)
            for w, s, wt in _parse_rime_yaml(p_zhwiki)
            if 2 <= len(w) <= 10 and not is_encyclopedia_noise(w)
        ]
        # 若文件本身带有效权重按降序取前 220K；若全部默认同权则优先保留 3..8 字高质量专名/作品名
        has_real_weights = len({wt for _, _, wt in zw_all[:1000]}) > 1
        if has_real_weights:
            zw_all.sort(key=lambda item: item[2], reverse=True)
        else:
            zw_all.sort(key=lambda item: (0 if 3 <= len(item[0]) <= 7 else (1 if len(item[0]) == 2 else 2), len(item[0])))
        zw_rows = zw_all[:max_zhwiki_phrases]
        max_zw = max((wt for _, _, wt in zw_rows), default=1)
        log_zw = math.log1p(max(1, max_zw))
        for idx, (word, syls, wt) in enumerate(zw_rows):
            if has_real_weights and log_zw > 0:
                ratio = math.log1p(max(0, wt)) / log_zw
            else:
                ratio = 1.0 - (idx / max(1, len(zw_rows)))
            if len(word) == 2:
                norm = int(24000 + 7000 * ratio)  # 2 字词上限 31,000，绝不抢占日常高频双字词
            else:
                norm = int(26000 + 14000 * ratio)  # 3..10 字专名/作品名 26,000..40,000
            _upsert_word(word_map, char_freq_acc, word, syls, norm)
        print(f"[TIER 3] zhwiki 入库: {len(zw_rows)} 条 (有效权重={has_real_weights})")

    # Tier 4: 萌娘百科 + 网络热词（2..10 字，2 字词压顶 31,000，3..10 字作品/角色 28,000..42,000）
    for label, path_opt, limit in [
        ("moegirl", _resolve_source(SOURCE_MOEGIRL), max_moegirl_phrases),
        ("web-slang", _resolve_source(SOURCE_WEBSLANG), 5000),
    ]:
        if path_opt is None:
            continue
        mg_all = [
            (w, s, wt)
            for w, s, wt in _parse_rime_yaml(path_opt)
            if 2 <= len(w) <= 10 and not is_encyclopedia_noise(w)
        ]
        mg_rows = mg_all[:limit]
        for word, syls, _ in mg_rows:
            if len(word) == 2:
                norm = 28500
            elif len(word) <= 7:
                norm = 36000 if label == "web-slang" else 35000
            else:
                norm = 32000
            _upsert_word(word_map, char_freq_acc, word, syls, norm)
        print(f"[TIER 4] {label} 入库: {len(mg_rows)} 条")

    # 叠加核心专业/口语/代表作品直通词
    for word, syls, freq in DOMAIN_WORDS:
        _upsert_word(word_map, char_freq_acc, word, syls, freq)
        for ch in word:
            char_freq_acc[ch] = max(char_freq_acc[ch], 8000)

    # 英文混输与伴随预测词库：en_50k（真实词频）+ rime-ice en/en_ext（规范品牌/科技大写）+ 内置精选保底
    eng_table: Dict[str, Tuple[str, int]] = {}  # lower -> (canonical_display, base_freq)

    def upsert_eng(word: str, freq: int, prefer_case: bool = False) -> None:
        if not _PURE_ENG_RE.match(word):
            return
        if sum(1 for c in word if c.isascii() and c.isalpha()) < 2:
            return
        lower = word.lower()
        old = eng_table.get(lower)
        if old is None:
            eng_table[lower] = (word, freq)
        else:
            old_w, old_f = old
            new_w = word if (prefer_case and any(c.isupper() for c in word)) else old_w
            eng_table[lower] = (new_w, max(old_f, freq))

    # 1) FrequencyWords en_50k.txt（取前 30,000 个纯规范英文词，按 log 频归一化至 28,000..55,000）
    if SOURCE_EN_50K.exists() and SOURCE_EN_50K.stat().st_size > 0:
        en_freq_rows: List[Tuple[str, int]] = []
        for raw_line in SOURCE_EN_50K.read_text(encoding="utf-8", errors="ignore").splitlines():
            parts = raw_line.strip().split()
            if len(parts) < 2:
                continue
            w = parts[0].strip()
            if not _PURE_ENG_RE.match(w) or len(w) > 24:
                continue
            try:
                cnt = int(parts[1])
            except ValueError:
                continue
            if cnt > 0:
                en_freq_rows.append((w, cnt))
            if len(en_freq_rows) >= 30_000:
                break
        if en_freq_rows:
            log_max = math.log1p(en_freq_rows[0][1])
            log_min = math.log1p(en_freq_rows[-1][1])
            span = max(1e-6, log_max - log_min)
            for w, cnt in en_freq_rows:
                ratio = (math.log1p(cnt) - log_min) / span
                norm = int(28_000 + 27_000 * ratio)
                upsert_eng(w, norm, prefer_case=False)
        print(f"[EN TIER 1] en_50k 入库: {len(en_freq_rows)} 条")

    # 2) rime-ice en.dict.yaml（基础规范词与首字母大写专名）
    if SOURCE_EN_MAIN.exists() and SOURCE_EN_MAIN.stat().st_size > 0:
        en_main_cnt = 0
        in_hdr = False
        for raw_line in SOURCE_EN_MAIN.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#"):
                continue
            if line == "---":
                in_hdr = True
                continue
            if line == "...":
                in_hdr = False
                continue
            if in_hdr:
                continue
            word = raw_line.split("\t")[0].strip()
            if not _PURE_ENG_RE.match(word):
                continue
            has_inner_upper = any(c.isupper() for c in word[1:])
            freq = 44_000 if has_inner_upper else 33_000
            upsert_eng(word, freq, prefer_case=has_inner_upper)
            en_main_cnt += 1
        print(f"[EN TIER 2] rime-ice en 入库: {en_main_cnt} 条")

    # 3) rime-ice en_ext.dict.yaml（高优互联网/科技缩写与品牌大小写）
    if SOURCE_EN_EXT.exists() and SOURCE_EN_EXT.stat().st_size > 0:
        en_ext_cnt = 0
        in_hdr = False
        for raw_line in SOURCE_EN_EXT.read_text(encoding="utf-8", errors="ignore").splitlines():
            line = raw_line.strip()
            if not line or line.startswith("#"):
                continue
            if line == "---":
                in_hdr = True
                continue
            if line == "...":
                in_hdr = False
                continue
            if in_hdr:
                continue
            word = raw_line.split("\t")[0].strip()
            if not _PURE_ENG_RE.match(word):
                continue
            has_upper = any(c.isupper() for c in word)
            freq = 47_500 if has_upper else 40_000
            upsert_eng(word, freq, prefer_case=True)
            en_ext_cnt += 1
        print(f"[EN TIER 3] rime-ice en_ext 入库: {en_ext_cnt} 条")

    # 4) 内置核心精选英文词高权保底（PureBoard / Direct2D / Endfield / PyTorch 等）
    for eng, freq in ENGLISH_WORDS:
        upsert_eng(eng, freq, prefer_case=True)

    for canonical, freq in eng_table.values():
        _upsert_word(word_map, char_freq_acc, canonical, [], freq, flags=FLAG_ENGLISH)
    print(f"[EN MERGED] 去重规范英文词总计: {len(eng_table)} 条")

    for sentence, _ in DOMAIN_CORPUS:
        for ch in sentence:
            if "\u4e00" <= ch <= "\u9fff":
                char_freq_acc[ch] = max(char_freq_acc[ch], 9000)

    return word_map, char_freq_acc, base_rows + ext_rows, log_pw


def write_pbdc(
    word_map: Dict[Tuple[str, str], Tuple[str, int, int, int]],
    base_rows: Sequence[Tuple[str, List[str], int]],
    log_pw: float,
) -> Tuple[Path, Dict[str, int]]:
    """序列化生成 PureBoard 二进制词库包 assets/pureboard.pbdc（含 16万+词条与 8万组真实 Bigram）。"""
    # 按 (freq desc, word asc) 排序赋予 word_id
    unique_words: Dict[str, Tuple[int, int, int]] = {}
    for (word, _key), (_, syl_len, flags, freq) in word_map.items():
        old = unique_words.get(word)
        if old is None or freq > old[2]:
            unique_words[word] = (syl_len, flags, freq)

    sorted_words = sorted(unique_words.items(), key=lambda kv: (-kv[1][2], kv[0]))
    word_to_id: Dict[str, int] = {w: idx for idx, (w, _) in enumerate(sorted_words)}
    word_freq: Dict[str, int] = {w: meta[2] for w, meta in sorted_words}

    # 建立全拼与简拼倒排映射
    full_postings_raw: Dict[str, Dict[int, int]] = defaultdict(dict)
    abbr_postings_raw: Dict[str, Dict[int, int]] = defaultdict(dict)

    for (word, key), (_, syl_len, flags, freq) in word_map.items():
        wid = word_to_id[word]
        # 严格隔离：仅中文词进入全拼倒排索引，避免 35k+ 英文词污染中文拼音检索
        if flags & FLAG_CHINESE:
            old_f = full_postings_raw[key].get(wid, -1)
            if freq > old_f:
                full_postings_raw[key][wid] = freq

        if (flags & FLAG_CHINESE) and syl_len >= 2:
            abbr = "".join(part[0] for part in key.split(" ") if part)
            if abbr:
                old_a = abbr_postings_raw[abbr].get(wid, -1)
                if freq > old_a:
                    abbr_postings_raw[abbr][wid] = freq

    # 构建字符串池与词条字节表
    string_pool = bytearray()
    str_cache: Dict[str, Tuple[int, int]] = {}

    def intern_str(s: str) -> Tuple[int, int]:
        cached = str_cache.get(s)
        if cached is not None:
            return cached
        raw = s.encode("utf-8")
        off = len(string_pool)
        string_pool.extend(raw)
        pair = (off, len(raw))
        str_cache[s] = pair
        return pair

    word_table_bytes = bytearray()
    for word, (syl_len, flags, freq) in sorted_words:
        s_off, s_len = intern_str(word)
        word_table_bytes.extend(
            struct.pack("<IHBBHH", s_off, s_len, flags, syl_len, min(65535, freq), 0)
        )

    postings_list: List[int] = []

    def build_key_table(
        raw_map: Dict[str, Dict[int, int]],
        limit_per_key: int,
        single_syllable_limit: int | None = None,
    ) -> bytearray:
        buf = bytearray()
        for key in sorted(raw_map.keys(), key=lambda k: k.encode("utf-8")):
            lim = single_syllable_limit if (single_syllable_limit is not None and " " not in key) else limit_per_key
            items = sorted(raw_map[key].items(), key=lambda x: (-x[1], x[0]))[:lim]
            start = len(postings_list)
            for wid, _ in items:
                postings_list.append(wid)
            k_off, k_len = intern_str(key)
            buf.extend(struct.pack("<IHHI", k_off, k_len, len(items), start))
        return buf

    # 单音节全拼键保留最多 120 条以彻底覆盖 8105 常用同音单字；多音节保留前 24 条
    full_key_bytes = build_key_table(full_postings_raw, limit_per_key=24, single_syllable_limit=120)
    abbr_key_bytes = build_key_table(abbr_postings_raw, limit_per_key=24)
    postings_bytes = struct.pack(f"<{len(postings_list)}I", *postings_list) if postings_list else b""

    # 构建 Bigram 搭配表（融合多场景语料 + 显式强语义规则 + 55.8万雾凇词库内生搭配挖掘）
    bigram_scores: Dict[Tuple[int, int], int] = {}
    for _, tokens in DOMAIN_CORPUS:
        for i in range(len(tokens) - 1):
            w1, w2 = tokens[i], tokens[i + 1]
            if w1 in word_to_id and w2 in word_to_id:
                pair = (word_to_id[w1], word_to_id[w2])
                bigram_scores[pair] = min(28000, bigram_scores.get(pair, 0) + 12000)

    # 额外强语义搭配规则（精准区分跨语境同音与超高频日常口语接续）
    explicit_bigrams = [
        ("哈密顿", "算符", 22000),
        ("算符", "的", 20000),
        ("的", "本征值", 18000),
        ("求解", "本征值", 22000),
        ("本征值", "与", 16000),
        ("能级", "简并度", 22000),
        ("激发态", "简并度", 22000),
        ("达到", "共识", 19000),
        ("达成", "共识", 25000),
        ("条款", "共识", 20000),
        ("推导", "公式", 24000),
        ("熵变", "公式", 25000),
        ("状态方程", "公式", 22000),
        ("注册", "异步回调", 22000),
        ("异步", "回调", 22000),
        ("接口", "超时", 22000),
        ("定位", "接口超时", 22000),
        ("轨道", "半径", 22000),
        ("去", "试试看", 18000),
        ("一起", "试试看", 18000),
        ("委婉", "的", 18000),
        ("的", "解释", 18000),
        ("计算", "机", 16000),
        ("量子", "力学", 20000),
        ("今天", "天气", 24000),
        ("天气", "真好", 22000),
        ("天气", "不错", 22000),
        ("真的", "不错", 22000),
        ("这", "个", 14500),
        ("这", "样", 14200),
        ("这", "是", 14200),
        ("这", "里", 13800),
        ("这", "么", 13600),
        ("真", "好", 14500),
        ("太", "好了", 22000),
        ("太", "棒了", 20000),
    ]
    for w1, w2, bonus in explicit_bigrams:
        if w1 in word_to_id and w2 in word_to_id:
            pair = (word_to_id[w1], word_to_id[w2])
            bigram_scores[pair] = max(bigram_scores.get(pair, 0), bonus)

    # 从雾凇 55.8 万词库中挖掘高价值的跨字/跨子词组合（控制总量并避免单字搭配压倒双字成词）
    priority_2char = {
        "这个", "这样", "这么", "这是", "这里", "这种", "这次", "这些",
        "那个", "那样", "那么", "那是", "那里", "那种", "那些", "哪里",
        "什么", "怎么", "可以", "没有", "不是", "觉得", "喜欢", "希望",
        "已经", "因为", "所以", "但是", "如果", "虽然", "现在", "知道",
        "今天", "明天", "昨天", "大家", "我们", "你们", "他们", "问题",
        "意思", "非常", "确实", "其实", "应该", "需要", "开始", "完成",
    }
    safe_log_pw = log_pw if log_pw > 0 else 10.0

    for phrase, _, raw_w in base_rows:
        plen = len(phrase)
        if plen < 2 or plen > 8:
            continue
        if not all("\u4e00" <= ch <= "\u9fff" for ch in phrase):
            continue

        if plen == 2:
            if phrase in priority_2char or raw_w >= 8000:
                c1, c2 = phrase[0], phrase[1]
                id1, id2 = word_to_id.get(c1), word_to_id.get(c2)
                if id1 is not None and id2 is not None:
                    b = min(15000, int(4200 + 9500 * (math.log1p(max(0, raw_w)) / safe_log_pw)))
                    if phrase in priority_2char:
                        b = max(b, 12500)
                    pair = (id1, id2)
                    if b > bigram_scores.get(pair, 0):
                        bigram_scores[pair] = b
            continue

        # 3..8 字短语：寻找最佳子词切分 (left, right)
        best_split = None
        best_rank = -1
        for sp in range(1, plen):
            left, right = phrase[:sp], phrase[sp:]
            f1 = word_freq.get(left)
            f2 = word_freq.get(right)
            if f1 is None or f2 is None:
                continue
            # 优先双方皆为 >=2 字词，其次高词频词带出常见字
            balance_bonus = 60000 if (len(left) >= 2 and len(right) >= 2) else 0
            rank_score = balance_bonus + f1 + f2
            if rank_score > best_rank:
                best_rank = rank_score
                best_split = (left, right)

        if best_split is not None:
            l_w, r_w = best_split
            pair = (word_to_id[l_w], word_to_id[r_w])
            add_score = int(4500 + 14000 * (math.log1p(max(0, raw_w)) / safe_log_pw))
            if len(l_w) >= 2 and len(r_w) >= 2:
                add_score += 3000
            prev_s = bigram_scores.get(pair, 0)
            bigram_scores[pair] = min(24000, max(prev_s, add_score) + (1500 if prev_s > 0 else 0))

    # 取分值最高的 150,000 组 Bigram 按 (prev_id, next_id) 升序写入（Rust 引擎二分扫描前提）
    top_bigrams = sorted(bigram_scores.items(), key=lambda kv: (-kv[1], kv[0]))[:150_000]
    top_bigrams.sort(key=lambda kv: kv[0])

    bigram_bytes = bytearray()
    for (p_id, n_id), bonus in top_bigrams:
        bigram_bytes.extend(struct.pack("<IIHH", p_id, n_id, min(65535, bonus), 0))

    # 计算 8 字节对齐偏移
    def align8(val: int) -> int:
        return (val + 7) & ~7

    off_word = align8(HEADER_SIZE)
    off_full = align8(off_word + len(word_table_bytes))
    off_abbr = align8(off_full + len(full_key_bytes))
    off_post = align8(off_abbr + len(abbr_key_bytes))
    off_bi = align8(off_post + len(postings_bytes))
    off_pool = align8(off_bi + len(bigram_bytes))
    total_size = off_pool + len(string_pool)

    out_buf = bytearray(total_size)
    header = struct.pack(
        "<8sIIIIIIQQQQQQ16s",
        PBDC_MAGIC,
        PBDC_VERSION,
        0,
        len(sorted_words),
        len(full_postings_raw),
        len(abbr_postings_raw),
        len(top_bigrams),
        off_word,
        off_full,
        off_abbr,
        off_post,
        off_bi,
        off_pool,
        b"\x00" * 16,
    )
    assert len(header) == HEADER_SIZE
    out_buf[0:HEADER_SIZE] = header
    out_buf[off_word : off_word + len(word_table_bytes)] = word_table_bytes
    out_buf[off_full : off_full + len(full_key_bytes)] = full_key_bytes
    out_buf[off_abbr : off_abbr + len(abbr_key_bytes)] = abbr_key_bytes
    out_buf[off_post : off_post + len(postings_bytes)] = postings_bytes
    out_buf[off_bi : off_bi + len(bigram_bytes)] = bigram_bytes
    out_buf[off_pool : off_pool + len(string_pool)] = string_pool

    pbdc_path = ASSETS_DIR / "pureboard.pbdc"
    pbdc_path.write_bytes(out_buf)
    print(
        f"[PBDC] 生成成功: {pbdc_path} ({total_size / (1024*1024):.2f} MB) | "
        f"词条={len(sorted_words)}, 全拼键={len(full_postings_raw)}, 简拼键={len(abbr_postings_raw)}, Bigram={len(top_bigrams)}"
    )
    return pbdc_path, word_to_id


def build_reranker_assets(
    word_map: Dict[Tuple[str, str], Tuple[str, int, int, int]],
    char_freq_acc: Dict[str, int],
) -> None:
    """基于共现 PMI-SVD 训练 64 维字符语义向量并导出静态形状 INT8 ONNX 模型。"""
    import onnx
    from onnx import TensorProto, helper, numpy_helper
    # 1. 构建 4,500+ 汉字词表（0=<PAD>, 1=<UNK>）
    ranked_chars = sorted(
        ((ch, sc) for ch, sc in char_freq_acc.items() if "\u4e00" <= ch <= "\u9fff"),
        key=lambda x: (-x[1], x[0]),
    )
    vocab: Dict[str, int] = {"<PAD>": 0, "<UNK>": 1}
    for ch, _ in ranked_chars[:4600]:
        if ch not in vocab:
            vocab[ch] = len(vocab)
    # 保证核心测试句全字一定入表
    for sentence, _ in DOMAIN_CORPUS:
        for ch in sentence:
            if "\u4e00" <= ch <= "\u9fff" and ch not in vocab:
                vocab[ch] = len(vocab)

    vocab_size = len(vocab)
    vocab_path = ASSETS_DIR / "reranker_vocab.json"
    vocab_path.write_text(json.dumps(vocab, ensure_ascii=False, indent=2), encoding="utf-8")

    # 2. 统计词内邻接共现 + 跨领域句窗口共现（定向强化领域语义簇）
    cooc = np.zeros((vocab_size, vocab_size), dtype=np.float32)

    # (a) 仅从高频核心词统计字间局部搭配，避免 50万+ 词表拖慢 SVD 或稀释日常语义簇
    for (word, _), (_, syl_len, flags, freq) in word_map.items():
        if not (flags & FLAG_CHINESE) or syl_len < 2 or freq < 33000:
            continue
        w_weight = max(0.2, (freq - 30000) / 15000.0)
        ids = [vocab.get(ch, 1) for ch in word]
        for i in range(len(ids)):
            if ids[i] <= 1:
                continue
            for j in range(len(ids)):
                if i == j or ids[j] <= 1:
                    continue
                dist = abs(i - j)
                cooc[ids[i], ids[j]] += w_weight / float(dist)

    # (b) 从领域语料句统计大窗口（全句双向）语义共现，强化上下文主题聚类
    for sentence, _ in DOMAIN_CORPUS:
        ids = [vocab.get(ch, 1) for ch in sentence if ch in vocab]
        for i in range(len(ids)):
            for j in range(len(ids)):
                if i == j or ids[i] <= 1 or ids[j] <= 1:
                    continue
                dist = abs(i - j)
                # 跨句领域主题权重放大，使物理/热力学/新闻/编程字簇在 SVD 子空间充分对齐
                cooc[ids[i], ids[j]] += 28.0 / (1.0 + 0.12 * dist)

    # 计算 Positive PMI 并进行 SVD 分解得到 64 维嵌入
    cooc += 1e-3 * np.eye(vocab_size, dtype=np.float32)
    total = float(cooc.sum())
    row_sum = cooc.sum(axis=1, keepdims=True) + 1e-6
    col_sum = cooc.sum(axis=0, keepdims=True) + 1e-6
    pmi = np.log((cooc * total) / (row_sum * col_sum) + 1e-9)
    ppmi = np.maximum(0.0, pmi).astype(np.float32)

    dim = 64
    u, s, _ = np.linalg.svd(ppmi, full_matrices=False)
    emb = u[:, :dim] * np.sqrt(np.maximum(s[:dim], 1e-6))
    # 清理 PAD/UNK 行
    emb[0, :] = 0.0
    emb[1, :] = 0.0
    # L2 标准化每个字向量并缩放后对称 INT8 量化
    norms = np.linalg.norm(emb, axis=1, keepdims=True) + 1e-6
    emb_norm = emb / norms
    emb_norm[0, :] = 0.0

    max_abs = float(np.max(np.abs(emb_norm))) or 1.0
    scale = np.float32(max_abs / 127.0)
    w_q = np.clip(np.round(emb_norm / scale), -127, 127).astype(np.int8)

    # 3. 构造静态形状 ONNX Opset 13 图：ctx_ids [1, 12], cand_ids [16, 12] -> scores [16]
    seq_len = 12
    batch_size = 16
    # 距离衰减权重（右侧靠近光标位置权重大）
    pos_weights = np.linspace(0.35, 1.0, seq_len, dtype=np.float32).reshape(1, seq_len, 1)

    init_wq = numpy_helper.from_array(w_q, name="W_emb_q")
    init_scale = numpy_helper.from_array(np.array([scale], dtype=np.float32), name="emb_scale")
    init_pos_w = numpy_helper.from_array(pos_weights, name="pos_weights")
    init_zero_i64 = numpy_helper.from_array(np.array(0, dtype=np.int64), name="zero_i64")
    init_eps = numpy_helper.from_array(np.array(1e-6, dtype=np.float32), name="eps")

    inp_ctx = helper.make_tensor_value_info("ctx_ids", TensorProto.INT64, [1, seq_len])
    inp_cand = helper.make_tensor_value_info("cand_ids", TensorProto.INT64, [batch_size, seq_len])
    out_scores = helper.make_tensor_value_info("scores", TensorProto.FLOAT, [batch_size])

    # 使用明确的 shape 常量避免 Opset 版本在 Reshape/Reduce 上产生歧义
    init_ctx_mshape = numpy_helper.from_array(np.array([1, seq_len, 1], dtype=np.int64), name="ctx_mshape")
    init_cand_mshape = numpy_helper.from_array(np.array([batch_size, seq_len, 1], dtype=np.int64), name="cand_mshape")
    init_out_shape = numpy_helper.from_array(np.array([batch_size], dtype=np.int64), name="out_shape")
    init_axes_1 = numpy_helper.from_array(np.array([1], dtype=np.int64), name="axes_1")

    nodes: List[onnx.NodeProto] = []
    for prefix, ids_name, mshape_name in [
        ("ctx", "ctx_ids", "ctx_mshape"),
        ("cand", "cand_ids", "cand_mshape"),
    ]:
        nodes.extend([
            helper.make_node("Gather", ["W_emb_q", ids_name], [f"{prefix}_q"], axis=0),
            helper.make_node("Cast", [f"{prefix}_q"], [f"{prefix}_f"], to=TensorProto.FLOAT),
            helper.make_node("Mul", [f"{prefix}_f", "emb_scale"], [f"{prefix}_deq"]),
            helper.make_node("Greater", [ids_name, "zero_i64"], [f"{prefix}_mask_b"]),
            helper.make_node("Cast", [f"{prefix}_mask_b"], [f"{prefix}_mask_f"], to=TensorProto.FLOAT),
            helper.make_node("Reshape", [f"{prefix}_mask_f", mshape_name], [f"{prefix}_mask_3d"]),
            helper.make_node("Mul", [f"{prefix}_mask_3d", "pos_weights"], [f"{prefix}_w"]),
            helper.make_node("Mul", [f"{prefix}_deq", f"{prefix}_w"], [f"{prefix}_weighted"]),
            helper.make_node("ReduceSum", [f"{prefix}_weighted", "axes_1"], [f"{prefix}_pool"], keepdims=0),
            helper.make_node("Mul", [f"{prefix}_pool", f"{prefix}_pool"], [f"{prefix}_sq"]),
            helper.make_node("ReduceSum", [f"{prefix}_sq", "axes_1"], [f"{prefix}_sqsum"], keepdims=1),
            helper.make_node("Add", [f"{prefix}_sqsum", "eps"], [f"{prefix}_sqeps"]),
            helper.make_node("Sqrt", [f"{prefix}_sqeps"], [f"{prefix}_norm_d"]),
            helper.make_node("Div", [f"{prefix}_pool", f"{prefix}_norm_d"], [f"{prefix}_norm"]),
        ])

    nodes.extend([
        helper.make_node("Transpose", ["ctx_norm"], ["ctx_norm_t"], perm=[1, 0]),
        helper.make_node("MatMul", ["cand_norm", "ctx_norm_t"], ["scores_2d"]),
        helper.make_node("Reshape", ["scores_2d", "out_shape"], ["scores"]),
    ])

    graph = helper.make_graph(
        nodes,
        "pureboard_context_reranker_int8",
        [inp_ctx, inp_cand],
        [out_scores],
        initializer=[
            init_wq,
            init_scale,
            init_pos_w,
            init_zero_i64,
            init_eps,
            init_ctx_mshape,
            init_cand_mshape,
            init_out_shape,
            init_axes_1,
        ],
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 13)])
    model.ir_version = 7
    onnx.checker.check_model(model)

    onnx_path = ASSETS_DIR / "context_reranker_int8.onnx"
    onnx.save(model, str(onnx_path))

    # 用 numpy 验证离线语义打分区分能力
    def np_eval(ctx_str: str, cands: Sequence[str]) -> List[Tuple[str, float]]:
        def enc(s: str, right_align: bool) -> np.ndarray:
            arr = [vocab[ch] for ch in s if ch in vocab]
            arr = arr[-seq_len:] if right_align else arr[:seq_len]
            out = np.zeros(seq_len, dtype=np.int64)
            if right_align and arr:
                out[seq_len - len(arr) :] = arr
            elif arr:
                out[: len(arr)] = arr
            return out

        deq = w_q.astype(np.float32) * float(scale)
        c_ids = enc(ctx_str, True)[None, :]
        c_mask = (c_ids > 0).astype(np.float32)[:, :, None] * pos_weights
        c_vec = (deq[c_ids] * c_mask).sum(axis=1)
        c_vec /= np.sqrt((c_vec ** 2).sum(axis=1, keepdims=True) + 1e-6)

        res = []
        for cand in cands:
            d_ids = enc(cand, False)[None, :]
            d_mask = (d_ids > 0).astype(np.float32)[:, :, None] * pos_weights
            d_vec = (deq[d_ids] * d_mask).sum(axis=1)
            d_vec /= np.sqrt((d_vec ** 2).sum(axis=1, keepdims=True) + 1e-6)
            score = float((d_vec @ c_vec.T)[0, 0])
            res.append((cand, score))
        return res

    s1 = np_eval("求解哈密顿", ["酸腐的本质知", "算符的本征值"])
    s2 = np_eval("多轮磋商达成", ["公示", "共识", "公式"])
    s3 = np_eval("热力学推导熵变", ["公示", "共识", "公式"])
    print(f"[ONNX] 模型检查通过: {onnx_path} ({onnx_path.stat().st_size / 1024:.1f} KB) | vocab={vocab_size}")
    print("  语义验证 1 (量子):", [(w, round(sc, 3)) for w, sc in s1])
    print("  语义验证 2 (新闻):", [(w, round(sc, 3)) for w, sc in s2])
    print("  语义验证 3 (热力):", [(w, round(sc, 3)) for w, sc in s3])


def main() -> None:
    import sys

    pbdc_only = "--pbdc-only" in sys.argv[1:]
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    word_map, char_freq_acc, base_rows, log_pw = collect_lexicon()
    write_pbdc(word_map, base_rows, log_pw)
    if not pbdc_only:
        build_reranker_assets(word_map, char_freq_acc)


if __name__ == "__main__":
    main()
