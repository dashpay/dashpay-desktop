# Simplified Chinese (zh-Hans) glossary

## Style

- **Address:** **您**, never 你. The official Android app and this app's present strings use it. Leave the pronoun out where the sentence is clear without it ("输入 PIN 码", not "请您输入您的 PIN 码"). Never 他/她 for another user: write 对方 or repeat {name}.
- **Tone:** short, plain, calm, like a good bank app. No 哦/啦/呢, no exclamation marks, no "哎呀". 请 only when asking the user to do something ("请重试").
- **Buttons and menu items:** verb or verb + object, no 请, no full stop: "发送", "复制地址", "发送 {amount}". Aim for 2–6 characters.
- **Progress:** "正在发送…", "正在同步…". **Done:** "已发送", "已复制". **Failed:** "无法…" or "…失败", then what to do.
- **Titles and labels:** no full stop. A yes/no title may be a question: "要发送这笔付款吗？"
- **Punctuation:** full-width ，。：；？！（） in Chinese text; 、 between items of a list. No space beside full-width punctuation. Half-width stays inside addresses, paths, numbers and English names.
- **Quotes:** “…” (inner ‘…’). Quote UI names and app-supplied names: “{who}”, 前往“活动”.
- **Ellipsis:** one … character (as in the English), not …… and not "...". **Dash:** avoid; use a comma or a new sentence.
- **Percent:** "5%", no space. **Colon:** ：, no space after.
- **Spacing:** one half-width space between Chinese and Latin letters, Western digits or a placeholder that holds them: "Platform 地址", "已发送 {amount}", "{count} 个币". No space when the placeholder holds Chinese (a translated UI name or category): "自动（{category}）", "“{settings}”中".
- **Numbers:** Western digits, comma grouping, decimal point: 1,000 DASH, 100,000,000 duffs, 0.5 DASH. No 万/亿 for amounts. Space between a number and its unit, Latin or Chinese ("0.5 DASH", "10 分钟").
- **Latin names:** Dash, DashPay, CoinJoin, InstantSend, Platform, WalletConnect, DASH, duffs, Evonode, Trezor, UTXO stay as written, never 达世 or 达世币. Join with a space: "Dash 地址", "DashPay 联系人", "Platform 手续费".
- **Placeholders:** Chinese needs no endings, but keep word order safe for any value: "向 {name} 付款", "来自 {name}", "金额：{amount}". Do not add 的 or a measure word that assumes what the value is. You may reorder placeholders.
- **Plurals:** only `other`. Add the measure word: {count} 笔交易 / 笔付款, {count} 位联系人 / 收款方, {count} 个币 / 地址 / 主节点 / 单词, {count} 张礼品卡, {count} 次确认, {count} 天 / 分钟, {count} 票.

## Terms

In a row with several terms, "/" or "；" keeps them in the same order.

### Navigation and actions

| English | 中文 | Note |
|---|---|---|
| Home | 主页 | |
| Activity | 活动 | the history screen, as in the official app |
| Pay | 付款 | a person, request or merchant; noun 付款 |
| Send | 发送 | |
| Receive | 接收 | screen and button; money that arrived: 已收款 |
| Scan | 扫描 | 扫描二维码 |
| Transfer (to someone) | 转账 | token: 转账；a username or name: 转让 |
| Transfer / Move (between the user's own balances) | 划转 | 正在划转…, 划转 {amount} |
| Move money | 划转资金 | |
| Swap | 兑换 | |
| More / Settings / Tools / Contacts | 更多 / 设置 / 工具 / 联系人 | contact: 联系人, not 好友 or 朋友 |
| Spend & buy | 消费与购买 | |
| Share (button) | 分享 | |
| Copy / Copied | 复制 / 已复制 | |
| Paste / Save | 粘贴 / 保存 | |
| Cancel | 取消 | stops a step or a payment not yet sent |
| Close; Dismiss | 关闭 | |
| Back | 返回 | |
| Next / Continue / Done | 下一步 / 继续 / 完成 | Resume: 继续 |
| Edit / Change (verb) | 编辑 / 更改 | |
| Delete | 删除 | data is destroyed |
| Remove | 移除 | taken out of a list or this app |
| Discard | 丢弃 | a draft or unsaved edits |
| Add | 添加 | |
| Try again / Retry | 重试 | Resend: 重新发送 |
| View / Show / Hide | 查看 / 显示 / 隐藏 | |
| Details / Review | 详情 / 核对 | "核对付款" before sending |
| Confirm / Accept / Ignore | 确认 / 接受 / 忽略 | Approve: 批准；Decline: 拒绝 |
| Lock / Unlock; Locked | 锁定 / 解锁；已锁定 | |
| Sign / Sign in | 签名 / 登录 | |
| Verify / Import / Export | 验证 / 导入 / 导出 | |
| Restore (a wallet) | 恢复 | Recover (stuck funds): 找回 |
| Back up / Reset / Rescan | 备份 / 重置 / 重新扫描 | |
| Abandon (a transaction) | 放弃 | chip: 已放弃 |
| Disconnect | 断开连接 | |
| Hold / Release (coins) | 暂留 / 释放 | held: 暂留中；"hold to confirm": 长按确认 |

### Money

| English | 中文 | Note |
|---|---|---|
| balance / amount | 余额 / 金额 | |
| fee / network fee / Platform fee | 手续费 / 网络手续费 / Platform 手续费 | |
| fee rate / proposal fee | 费率 / 提案费 | |
| transaction / transaction ID | 交易 / 交易 ID | |
| payment / payment request / payment link | 付款 / 付款请求 / 付款链接 | |
| recipient | 收款方 | |
| address / address book | 地址 / 地址簿 | |
| note (the user's own) | 备注 | |
| note (a hint) | 提示 | |
| memo (from a payment request) / memo (swap) | 附言 / Memo | |
| label | 标签 | |
| change (coins back) / change address | 找零 / 找零地址 | |
| coin / UTXO | 币 / UTXO | 零钱 is wrong |
| coin control | 选币 | |
| confirmation / confirmed / confirming | 确认 / 已确认 / 确认中 | |
| pending | 待处理 | a transaction awaiting the network: 待确认 |
| unconfirmed | 未确认 | |
| locked by InstantSend | 已由 InstantSend 锁定 | always name InstantSend |
| block / block height | 区块 / 区块高度 | |
| spendable / available | 可用 | 可用余额 |
| on hold | 暂留中 | reserved: 已预留 |
| exchange rate | 汇率 | |
| limit / minimum / maximum | 限额 / 最低 / 最高 | "Max" button: 最大；"at most {x}": 最多 {x} |
| expires / expired | 到期 / 已过期 | |
| refund | 退款 | return own funds to wallet: 退回 |
| order (gift card, swap) / order (sorting) | 订单 / 顺序 | |
| quote | 报价 | |
| gift card / merchant | 礼品卡 / 商户 | |
| barcode / card number / card PIN | 条形码 / 卡号 / 卡片 PIN 码 | |
| income / expense (tax) | 收入 / 支出 | |
| transfer in / transfer out (tax) | 转入 / 转出 | |
| internal (tax) | 内部 | alone; never 内部转账 |

### Wallet and keys

| English | 中文 | Note |
|---|---|---|
| wallet | 钱包 | |
| recovery phrase, recovery words | 助记词 | 12 个单词的助记词; one word of it: 单词 |
| extra recovery word | 额外恢复词 | phone wording for BIP39 passphrase |
| BIP39 passphrase | BIP39 密码短语 | never without "BIP39" |
| passphrase (unlocks the wallet file) | 钱包密码 | titles, fields, prompts: always with 钱包 |
| password (anything else) | 密码 | password manager: 密码管理器 |
| PIN | PIN 码 | |
| biometrics / fingerprint / face | 生物识别 / 指纹 / 面容 | Face ID: 面容 ID；Touch ID: 触控 ID；Windows Hello unchanged |
| private key / public key / extended public key | 私钥 / 公钥 / 扩展公钥 | |
| viewing key / Key (of an identity) | 查看密钥 / 密钥 | never 钥匙；keyboard key: 键 |
| watch-only wallet | 观察钱包 | chip: 观察 |
| hardware wallet | 硬件钱包 | |
| backup | 备份 | |
| encrypt / decrypt / auto-lock | 加密 / 解密 / 自动锁定 | |
| derivation path / message signature | 派生路径 / 消息签名 | |

### Shielded

| English | 中文 | Note |
|---|---|---|
| Shielded (label alone, tile, chip) | 屏蔽余额 | route ends and table cells ("Platform → Shielded"): 屏蔽 |
| Shielded balance | 屏蔽余额 | |
| to Shielded / Move to Shielded | 到屏蔽余额 / 转入屏蔽余额 | |
| from Shielded | 从屏蔽余额 | |
| Shielded address / Shielded payment | 屏蔽地址 / 屏蔽付款 | |
| Shield (verb) | 转入屏蔽 | button "转入屏蔽"; "将 {amount} 转入屏蔽余额" |
| Unshield | 转出屏蔽 | "从屏蔽余额转出 {amount}" |
| shielding / unshielding | 正在转入屏蔽… / 正在转出屏蔽… | |
| shielded / unshielded (done) | 已转入屏蔽 / 已转出屏蔽 | |
| Transparent | 透明 | |

### Platform

| English | 中文 | Note |
|---|---|---|
| Platform / Platform balance | Platform / Platform 余额 | |
| identity / identity balance / DashPay balance | 身份 / 身份余额 / DashPay 余额 | |
| credits | 积分 | never for identity balance |
| Top Up | 充值 | |
| Withdraw / withdrawal | 提取 | "提取已提交" |
| username / contested username | 用户名 / 竞争用户名 | non-contested: 非竞争用户名 |
| display name / profile / profile picture | 显示名称 / 个人资料 / 头像 | |
| contact request | 联系人请求 | |
| invitation / register | 邀请 / 注册 | |
| token / document / contract | 代币 / 文档 / 合约 | |

### Sync and CoinJoin

| English | 中文 | Note |
|---|---|---|
| network / Mainnet / Testnet | 网络 / 主网 / 测试网 | |
| sync / syncing / synced / up to date | 同步 / 正在同步 / 已同步 / 已是最新 | |
| peer / node / header | 对等节点 / 节点 / 区块头 | |
| connection / offline | 连接 / 离线 | |
| mix / mixing / mixed coins | 混币 / 混币中 / 已混币资金 | |
| rounds / denomination / session | 轮数 / 面额 / 会话 | "{count} 轮" |

### Masternodes and governance

| English | 中文 | Note |
|---|---|---|
| masternode / evonode | 主节点 / Evonode | |
| shared masternode / share (of a masternode) | 共享主节点 / 份额 | |
| standby / dissolve / dissolution | 备用 / 解散 / 解散 | standby file: 备用文件 |
| collateral / collateral transaction | 抵押金 / 抵押交易 | |
| owner key / operator key / voting key | 所有者密钥 / 操作者密钥 / 投票密钥 | |
| payout address / payout / operator reward | 收益地址 / 收益发放 / 操作者奖励 | not 付款地址: that reads as Pay |
| service address / registration | 服务地址 / 注册 | |
| banned (PoSe) | 因 PoSe 被封禁 | chip: PoSe 封禁 |
| proposal / budget / superblock | 提案 / 预算 / 超级区块 | |
| vote; yes / no / abstain | 投票；赞成 / 反对 / 弃权 | |
| voting deadline / quorum | 投票截止时间 / 仲裁组 | |
| funding (of a proposal) / funded | 拨款 / 已拨款 | |
| funding (paying for a registration) / funding limit | 出资 / 支出上限 | |

### Settings

| English | 中文 | Note |
|---|---|---|
| appearance / light / dark | 外观 / 浅色 / 深色 | |
| language / currency | 语言 / 货币 | |
| notifications / security | 通知 / 安全 | |
| advanced / developer options / experimental | 高级 / 开发者选项 / 实验性 | |
| discreet mode / hide balances | 隐私模式 / 隐藏余额 | |
| permission / location / camera | 权限 / 位置 / 相机 | |
| update / restart / release notes | 更新 / 重启 / 更新说明 | |
| diagnostics / log | 诊断 / 日志 | |

## Traps

1. **屏蔽 also means "block/mute".** Use it only for Shielded, and as a verb only in 转入屏蔽 / 转出屏蔽 ("屏蔽 {amount}" reads as "block the amount"). Blocking a user is 拉黑, a PoSe ban is 封禁, a blocked username is 被禁用.
2. **Unknown is not failed.** Unknown outcome: "付款状态未知" / "可能已发送。再次付款前请先查看活动。" Write "未发送" or "失败" only when nothing left the wallet.
3. **Promising arrival.** "may still go through" is "仍可能完成", never "即将到账" or "正在到账". "on its way" is "在途", not "已到账". "sent" (已发送) is not "confirmed" (已确认).
4. **Secrets:** 助记词, 钱包密码, BIP39 密码短语, 密码 and PIN 码 are five different things. Never 种子, 私钥 or 备份词 for the recovery phrase, never bare 密码 for the passphrase.
5. **Fee** is 手续费. Never 费用, 成本 or 价格 (价格 only for a market or listing price).
6. **Own moves** are named (划转, 充值, 提取, 转入屏蔽). Never 内部转账.
7. **Abandon** is 放弃 and does not stop the payment on the network. Never 取消, 撤销 or 撤回, and keep the warning that it may still confirm.
8. **Irreversible:** "此操作无法撤销。" Not "不能取消" or "不可挽回".
9. **Withdraw** is 提取, not 提现 (cash to a bank) or 取现. **Top Up** is 充值, not 存款.
10. **Lock words:** wallet or coin lock 锁定; InstantSend lock "已由 InstantSend 锁定" (a confirmation, not frozen money). Never 冻结.
11. **One English word, two meanings:** change 找零 / 更改; share 分享 / 份额; order 订单 / 顺序; balance is 余额, never 平衡.
12. **Machine Chinese:** write "出错了", not "有些事情出错了"; "无法保存", not "不能够进行保存"; no "成功地", "进行…操作", "您的钱包的余额". "Make sure…" is "请确认…".
13. **Masternode collateral** (抵押金, stays the owner's) is not the **proposal fee** (提案费, not refunded). Never call the proposal fee 抵押金 or 押金.
