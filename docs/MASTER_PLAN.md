# NexBitra — الخطة الشاملة (Master Plan)

> الحالة: **v0.1 "Spark"** مبني فعلاً (انظر §1). كل ما عداه خطة مرحلية قابلة للتنفيذ.
> مبدأ ثابت: **لا نخترع خوارزميات تشفير بأنفسنا** — نبتكر على مستوى البروتوكول والنظام، ونستخدم primitives موثّقة ومُراجَعة (§8).

## 0. الرؤية
نظام تشغيل مستقل، آمن بالتصميم، خفيف، وأصلي للذكاء الاصطناعي، بلغة واحدة (Nex) تغطي السكربتات والتطبيقات وأدوات الأمن والواجهات، مع نواة بـ Rust + Assembly.

**ما يميزه عن السوق (المشاكل التي نحلّها):**
| مشكلة السوق | الحل في NexBitra |
|---|---|
| ثغرات الذاكرة (~70% من CVEs) | النواة والدرايفرز Rust، وNex آمنة الذاكرة بالتصميم |
| تطبيق يرى كل شيء (ملفات/كاميرا/شبكة) | **Capabilities فقط**: التطبيق لا يملك أي صلاحية غير الموجودة في manifest |
| "جحيم" إعداد بيئة AI (CUDA/drivers/versions) | AI runtime جزء من النظام، تسريع موحد، لا تعارض إصدارات |
| تحديثات تكسر النظام | نظام غير قابل للتعديل + تحديث ذري + rollback فوري |
| Dependency hell | حزم content-addressed (hash هو الهوية)، build قابل لإعادة الإنتاج |
| وكلاء AI خطرون على الجهاز | الوكيل يعمل داخل sandbox بـ capability tokens مؤقتة وسجل تدقيق |
| تضخم النظام وبطؤه | نواة صغيرة، بدون خدمات خلفية افتراضية، إقلاع < 1 ثانية |

## 1. ما هو منجز الآن (v0.5) — مُختبر فعلياً في QEMU
- **Boot بـ Assembly**: Multiboot → 32-bit → paging (4GiB) → long mode → Rust (`kernel/src/boot.rs`).
- **النواة (Rust `no_std`)**:
  - GDT + TSS (مع IST مخصص لـ double-fault)، IDT، معالجات استثناءات (#DE #BP #UD #DF #GP #PF) بتقارير مقروءة.
  - PIC + PIT بتردد 100Hz، **Scheduler استباقي** (round-robin، 10ms) مع تبديل سياق مكتوب بالـ Assembly (`isr.rs`)، مهام kernel threads بـ stacks خاصة، sleep/kill/ps.
  - **مدير الذاكرة الفيزيائية** (bitmap) يقرأ خريطة Multiboot، heap allocator، أقسام حرجة بتعطيل المقاطعات.
  - **PCI enumeration**، RTC، CPUID، VGA + Serial + PS/2.
- **عزل حقيقي (ring 3)** — جديد في v0.3:
  - كل برنامج Nex (`run` / `pkg run` / `spawn`) يعمل في **عملية مستقلة بجداول صفحات خاصة** (`vmm.rs`)، وذاكرة النواة محمية (supervisor-only).
  - مفسّر Nex نفسه (`user/nexrt`) يعمل في ring 3 ويتكلم مع النواة فقط عبر **syscalls (`int 0x80`)** تتحقق النواة من صلاحياتها (capabilities).
  - **اختبار هجمات** (`usertest`): كتابة/قراءة ذاكرة النواة، `cli`، `hlt`، قسمة على صفر، تعليمة غير مشروعة — كلها تُقتل بالـ fault المناسب والنواة تكمل، **وبدون تسريب أي frame**.
  - `kill` على عملية ring 3 تُرجع ذاكرتها بالكامل (مُتحقق منه: 16 MiB ذهبت وعادت).
- **تخزين دائم — NexFS** (v0.4): copy-on-write، جدول inodes **مُنسوخ مرتين بأرقام أجيال + SHA-256** (يُصلح نفسه عند الإقلاع)، SHA-256 لكل ملف يُتحقق منه عند كل قراءة، بدون bitmap (المساحة الحرة تُشتق من الـ extents فلا تتعارض أبداً). اختبار يقطع الكهرباء بعد **كل** كتابة ممكنة أثناء overwrite/create/delete والنتيجة دائماً حالة قديمة كاملة أو جديدة كاملة. درايفر virtio-blk، وأداة `nexfs` على الجهاز المضيف. الحزم تُحمَّل من القرص وتُرفض إن تلفت.
- **الشبكة** (v0.5): crate `nexnet` من الصفر: Ethernet/ARP/IPv4/ICMP/UDP/**DHCP/DNS**/**TCP** (handshake، إعادة إرسال بـ backoff، FIN/RST، listen/accept). مُختبر على الجهاز بـ stack-ين وخسارة حزم عشوائية 25% (وجد الاختبار bug حقيقي وأُصلح). درايفر virtio-net. **مُختبر على الإنترنت الفعلي**: DHCP، DNS لـ example.com، تحميل HTTP 300KB وحفظه على NexFS، **وخادم HTTP داخل النظام** (`httpd`) يخدم ملفات القرص (26 طلب منها 20 متوازية).
- **صلاحية `net`**: برنامج Nex لا يستطيع `http_get` إلا إن أعلن `net` في الـ manifest (اختبار: `leaky` رُفض ولم يصل شيء للخادم).
- **لغة Nex**: lexer/parser/interpreter (no_std)، immutable افتراضياً، checked arithmetic، فحص حدود، fuel + recursion limits، أخطاء بموقع. مكتبة قياسية (sort, split, join, slice, range, upper/lower/trim, ord/chr, ...) وواجهة `Host::ext_call` لدوال النظام.
- **نموذج الصلاحيات (Capabilities) يعمل فعلاً**: الدوال الحساسة (`sleep/ticks` ← `time`، `sha256` ← `crypto`، `random`) ترفضها النواة لأي حزمة لم تُعلن عنها في manifest (انظر `pkg run sneaky`).
- **صيغة `.nex`**: header + أقسام + manifest + SHA-256 (متجهات NIST) + parser دفاعي؛ النواة ترفض أي حزمة معدّلة.
- **موجه الأوامر `nsh`**: `help sysinfo mem uptime lspci ps spawn kill sleep nex repl run pkg ls cat write rm int3 crash reboot poweroff`.
- **أدوات مضيفة**: `nexc` (run/check/REPL)، `nexpkg` (pack/inspect/verify/run). `scripts/qtest.sh` لاختبار النواة آلياً عبر serial.

**حدود صادقة لـ v0.5:** لا TLS بعد (HTTP فقط)، TCP بدون SACK/congestion control متقدم ولا window-scaling، httpd يخدم اتصالاً واحداً في كل مرة، NexFS بدون مجلدات حقيقية (أسماء بـ `/`) وحد 124 ملفاً، الشبكة polling (بدون مقاطعات)، عملية واحدة لا تتشارك ذاكرة مع غيرها لكن لا يوجد IPC بعد، الصفحات RWX (W^X لاحقاً)، 8 MiB ثابتة لكل عملية، مفسّر وليس compiler، single-core، لا شبكة/قرص/GPU/UI رسومي، لا توقيع رقمي (hash فقط)، لا نموذج AI بعد.
**المتبقي من M1:** W^X/NX، ELF loader عام، IPC بالـ capabilities، APIC/SMP، `syscall/sysret` السريع.

## 2. المعمارية
```
 Apps (.nex)  ─ Nex SDK ─ UI toolkit / Web / AI API
 ───────────────────────────────────────────────────
 Userspace services (Rust, عزل كامل، IPC بالـ capabilities)
   net · fs · gfx/compositor · audio · aid (AI daemon) · pkgd
 ───────────────────────────────────────────────────
 Microkernel (Rust): scheduler, VM, IPC, caps, interrupts
 Assembly: boot, context switch, syscall entry, interrupt stubs, crypto/SIMD kernels
 ───────────────────────────────────────────────────
 Hardware (x86_64 ثم aarch64 / RISC-V)
```
قرار: **Microkernel** — الدرايفرز في userspace معزولة؛ انهيار درايفر لا يُسقط النظام، ويقلّص سطح الهجوم.

## 3. خارطة الطريق
| المرحلة | المدة التقديرية | المخرجات |
|---|---|---|
| **M1 Core** | 3–4 شهور | GDT/IDT/TSS، interrupts (APIC)، physical+virtual memory manager، scheduler (preemptive, SMP)، syscalls، ring3، IPC |
| **M2 Drivers** | 4–5 شهور | PCIe، AHCI/NVMe، USB (xHCI) + HID، virtio (blk/net/gpu)، UEFI boot، framebuffer، ACPI |
| **M3 Storage/FS** | 3 شهور | **NexFS**: copy-on-write، snapshots، checksums لكل block، تشفير على مستوى الـ volume، time-travel |
| **M4 Network** | 3–4 شهور | TCP/IP stack بـ Rust، DHCP/DNS، Ethernet+WiFi، **NexTLS** (§8) |
| **M5 Nex compiler** | 4–6 شهور | bytecode VM → native codegen (LLVM أو backend خاص)، type inference، ownership مبسّط، modules، package manager |
| **M6 UI/UX** | 5–6 شهور | **Aurora**: compositor GPU، toolkit بـ Nex، themes، accessibility، RTL/عربي من اليوم الأول |
| **M7 Web** | 4–6 شهور | **NexWeb**: متصفح + engine (HTML/CSS/JS-subset) + إطار ويب مخصص (§6) |
| **M8 AI** | مستمر من M4 | runtime أصلي + نموذج NexMind (§7) |
| **M9 Apps** | مستمر | محرر صور، مونتاج، IDE، Terminal، File manager (§9) |
| **M10 Server** | 3 شهور | **NexServer**: نسخة headless، containers بـ capabilities، orchestrator، live-patching |
| **M11 Hardening** | مستمر | fuzzing، formal verification للأجزاء الحرجة، audit خارجي، bug bounty |

## 4. لغة Nex — التصميم
**الهدف:** تعبيرية Rust بدون منحنى تعلم قاسٍ، وأمان أعلى في سياق نظامنا.
- **قائم الآن:** `fn/let/mut`، `int/str/bool/array`، `if/while/for`، تحقق أنواع للحدود، أخطاء بموقع.
- **قادم:** أنواع مجمعة (`struct/enum`)، `match` شامل، generics، traits، `Result/Option` بدون `null`، ownership/borrowing مبسّط، `async`.
- **ميزات فريدة مخطط لها:**
  - **Effects/Capabilities في النوع:** دالة تقرأ ملفاً يجب أن يظهر ذلك في توقيعها: `fn load() -> Bytes uses fs.read` — المترجم يمنع أي استدعاء بدون الصلاحية.
  - **`secret<T>`**: نوع لا يمكن طباعته/تسجيله/إرساله بالشبكة ويُمسح من الذاكرة عند الإسقاط.
  - **Units & tensors كأنواع أصلية**: `Tensor<f32, [B, 768]>` مع فحص الأشكال وقت الترجمة (تفادي أخطاء shape في AI).
  - **`#[constant_time]`**: المترجم يرفض تفرعات تعتمد على بيانات سرية.
  - **Deterministic mode**: ينتج نفس البايتات دائماً (builds قابلة للإعادة).
  - عربي/RTL في المعرّفات والنصوص كمواطن من الدرجة الأولى.
- **Targets:** `.nx` مصدر → `.nex` حزمة (bytecode موقّع + assets + manifest) → native AOT اختيارياً.
- لا تعمل على أي نظام آخر **بقرار**: الـ runtime يتحقق من توقيع NexBitra والـ capabilities؛ (النسخة المضيفة `nexc` للتطوير فقط).

## 5. صيغة `.nex` (v1 منجز → v2 مخطط)
v2: توقيع **Ed25519 + ML-DSA (هجين ما بعد الكم)**، sections مضغوطة (zstd)، delta updates، شهادة المطوّر + **transparency log** لكل الحزم (أي تلاعب يُكشف علناً)، `sbom` مدمج، سياسات capability مع أسباب مقروءة للمستخدم ("لماذا يطلب هذا التطبيق الكاميرا؟").

## 6. الويب
- **NexWeb Framework**: components بلغة Nex، SSR افتراضي، reactive signals، لا مكتبات npm (سلسلة توريد مغلقة)، الأمان: CSP صارمة افتراضياً، لا `eval`.
- **NexWeb Engine**: يبدأ بـ HTML/CSS/Nex-WASM subset؛ كل tab = process معزول بـ capabilities.
- **Nex → WebAssembly** target: نفس اللغة على السيرفر والمتصفح (ويمكن تشغيل تطبيقات الويب خارج NexBitra، لكن التطبيقات الأصلية `.nex` لا).

## 7. الذكاء الاصطناعي (جزء من النواة/الخدمات)
**أ) AI Runtime (`aid`)**: خدمة نظام لتحميل/تشغيل النماذج (GGUF/safetensors)، جدولة GPU/NPU/CPU موحدة، **zero-copy tensors** بين العمليات، quantization، KV-cache مشترك، تعمل offline بالكامل ومع fallback اختياري online.
**ب) NexMind (المساعد):**
1. *المرحلة 1 (واقعية):* نبدأ من نموذج مفتوح الرخصة صغير (1–8B، quantized) ونعمل له **fine-tune/LoRA** على: وثائق NexBitra، لغة Nex، أوامر الشل، أدوات الأمن. تدريب نموذج من الصفر يحتاج آلاف الـ GPU-hours وبيانات ضخمة — لا يتم على هذه البيئة؛ يحتاج عتاد تدريب/ميزانية (نقدّر تكلفة ومواصفات في مرحلة لاحقة).
2. *RAG محلي:* فهرسة ملفات المستخدم والوثائق (offline، مشفّر).
3. *Agent بأمان:* كل إجراء (فتح ملف، تشغيل أمر) يمر عبر **capability token مؤقت** + تأكيد المستخدم للأفعال الحساسة + سجل تدقيق غير قابل للتعديل → يمنع prompt-injection من تنفيذ أضرار.
4. *تكامل:* `?` في الـ nsh يسأل المساعد؛ يشرح الأخطاء؛ يكتب/يصلح كود Nex؛ يعمل داخل Aurora كمساعد صوتي/نصي.
**ج) AI Dev Platform:** `nex train/serve/eval`، notebooks أصلية، reproducible training (seed + hash للبيانات)، تتبع تجارب مدمج.

## 8. التشفير والأمان
**قاعدة:** primitives موثّقة فقط (ChaCha20-Poly1305/AES-GCM، X25519، Ed25519، SHA-2/3، BLAKE3، Argon2id، ML-KEM/ML-DSA). *ابتكارنا في التركيب:*
- **NexTLS**: بروتوكول ناقل مشفّر هجين (X25519 + ML-KEM)، forward secrecy، بدون قوائم cipher-suites قديمة (إصدار واحد، لا downgrade).
- **Keystore** في عملية معزولة (وTPM/Secure Enclave عند توفره)؛ المفاتيح لا تغادر الـ keystore أبداً (apps تطلب عمليات لا مفاتيح).
- **NexFS encryption**: مفتاح لكل ملف/volume، تدوير تلقائي.
- **Secure/Measured boot**، تحديثات موقّعة، ASLR/CFI/stack canaries/W^X دائماً.
- أي مكوّن تشفير حرج يخضع لمراجعة خارجية قبل أي ادعاء "آمن".
- الـ SHA-256 الحالي مكتوب من المواصفة ومُختبر بمتجهات رسمية، وللاستخدام التكاملي فقط حتى المراجعة.

## 9. البرامج (كلها بلغة Nex، لا تعمل خارج NexBitra)
| الفئة | البرنامج | ملاحظات تصميم |
|---|---|---|
| تصميم | **NexPaint** (فوتوشوب) | طبقات غير مدمّرة، GPU filters، أداة AI (inpaint/remove bg) محلية، صيغة مشروع مفتوحة |
| مونتاج | **NexCut** | timeline، proxy تلقائي، تسريع ترميز، ترجمة/تفريغ صوتي AI offline |
| مطور | **NexCode** IDE + **nexc/nexpkg** | LSP أصلي، مساعد AI، debugger |
| نظام | Terminal، Files، Monitor، Settings | |
| ويب | **NexWeb** browser | §6 |
| أمان | **NexSec Suite** (أدناه) | |

**NexSec Suite** (للاستخدام الدفاعي/المصرّح به): `nexscan` (مسح شبكة/منافذ لأصول تملكها)، `nexaudit` (تدقيق إعدادات النظام)، `nexfuzz` (fuzzer لتطبيقات Nex)، `nexsniff` (تحليل حزم)، `nexvault` (مدير أسرار)، `nexforensics` (تحليل snapshots/logs)، `nexguard` (مراقبة سلوك العمليات + كشف شذوذ بـ AI)، `nexscan-web` (فحص تطبيقات ويب مصرّح بها)، `nexpki` (إدارة شهادات). كلها تتطلب capabilities صريحة، وتسجّل كل نشاط، وتشترط نطاق/إذن معلن للأدوات الهجومية.

## 10. أفكار فريدة (تميّز المنتج)
1. **Time-Travel OS**: snapshots مستمرة؛ ارجع بالنظام/التطبيق/الملف لأي لحظة.
2. **Permission-by-intent**: بدل "اسمح بالكاميرا"، يرى المستخدم "هذا التطبيق يريد تصوير مستند لمرة واحدة" — صلاحيات مؤقتة ضيقة.
3. **Reproducible everything**: النظام كله يُبنى من hash واحد (مثل Nix لكن مدمج وبسيط).
4. **AI-native scheduler**: يعرف أحمال الاستدلال/التدريب ويوزع الذاكرة/الطاقة (بدون thermal throttling مفاجئ).
5. **Live kernel patching** للسيرفرات بدون إعادة إقلاع.
6. **Sandbox داخل الـ sandbox للـ AI agents** مع "ميزانية" (وقت/شبكة/ملفات) قابلة للقياس.
7. **Privacy ledger**: لوحة تعرض بدقة كل ما وصلته التطبيقات (من/متى/لماذا).
8. **Arabic-first UX**: RTL كامل، خطوط، إدخال، تحويل صوت→نص عربي offline.
9. **Energy-aware UI**: أوضاع تكيّف المعدل/الجودة حسب البطارية والمهمة.
10. **Single-language stack**: من الـ shell إلى المتصفح إلى أدوات الأمن بنفس اللغة والـ toolchain.

## 11. UI/UX (Aurora)
Compositor بـ GPU (Vulkan-like API خاص + virtio-gpu أولاً)، تصميم: مساحات عمل، شريط أوامر عام (Ctrl+Space) يبحث في الملفات/الأوامر/الذكاء الاصطناعي، motion بميزانية 60/120fps، dark/light تلقائي، accessibility (قارئ شاشة، تباين، لوحة مفاتيح كاملة)، Design system موحّد مكتوب بـ Nex. نبدأ بـ framebuffer + toolkit بسيط ثم نرتقي.

## 12. الاختبار والجودة
CI: build + unit + QEMU boot tests آلية (مثل اختبار serial الحالي)، fuzzing مستمر لكل parser (`.nex`، Nex، شبكة)، Miri/loom للأجزاء `unsafe`، تغطية، و"unsafe budget": أي `unsafe` يحتاج تعليق يشرح الـ invariant.

## 13. الفريق والمخاطر
- مشروع بهذا الحجم = **فريق** (نواة، شبكة، UI، لغة، AI، أمان) على سنوات. أقصر مسار للقيمة: **M1→M5** (نظام يعمل + لغة + حزم) ثم نصدر نسخة "NexBitra Dev" للمطورين/AI قبل التوسع.
- أكبر المخاطر: دعم العتاد (الحل: virtio أولاً + هدف عتاد محدد)، تبنّي المطورين (الحل: ممتاز في الـ DX + أدوات AI)، التشفير (الحل: primitives مُراجعة فقط).

## 14. الخطوة التالية المقترحة
1. **NexTLS** (X25519 + ChaCha20-Poly1305 من مكتبات مُراجَعة، بروتوكول بإصدار واحد) ثم HTTPS.
2. **Nex compiler**: bytecode VM ثم native؛ structs/enums/match/traits؛ نظام effects/capabilities في الأنواع.
3. **IPC بالـ capabilities** + نقل fs/net إلى خدمات user-space (microkernel فعلي).
4. **Framebuffer + compositor (Aurora)** ثم Terminal رسومي وأول تطبيقات (محرر نصوص → NexPaint).
5. **AI runtime**: تحميل نموذج GGUF صغير مُكمّم وتشغيله على CPU داخل عملية معزولة، ثم NexMind.
6. NexFS v2: مجلدات، snapshots (time-travel)، تشفير.
