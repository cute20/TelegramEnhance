package io.github.telegramenhance.transfer;

import io.github.telegramenhance.library.ResourceModels.*;
import io.github.telegramenhance.library.ResourceService;
import io.github.telegramenhance.telegram.BotReader;
import io.github.telegramenhance.telegram.DownloadFileReader;
import io.github.telegramenhance.telegram.TelegramService;
import io.github.telegramenhance.transfer.DownloadModels.*;
import jakarta.annotation.PreDestroy;
import java.nio.file.Path;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.LongSupplier;
import java.util.function.Supplier;
import org.springframework.stereotype.Service;

/** Bot pagination keeps scoped replies separate from library/channel authorization. */
@Service
public final class BotDownloadService {
    private static final long TTL_MILLIS = TimeUnit.MINUTES.toMillis(10);
    private static final int DEFAULT_GROUP_INTERVAL_SECONDS = 60;
    private record BotKey(String account, String chat) { }
    private record Cooldown(long started, long millis) {
        long remaining(long now) { return Math.max(0, millis - elapsedMillis(now, started)); }
    }
    private final Map<BotKey, Cooldown> botCooldowns = new HashMap<>();
    private final ResourceService work;
    private final BotReader reader;
    private final TelegramService telegram;
    private final DownloadFileReader files;
    private final DownloadRepository repository;
    private final DownloadPaths paths;
    private final LongSupplier clock;
    private final ExecutorService preparationWorker = new ThreadPoolExecutor(1,1,0,TimeUnit.MILLISECONDS,
            new ArrayBlockingQueue<>(4),Thread.ofPlatform().name("bot-download-preparation").daemon(true).factory());
    private final LinkedHashMap<String,Creation> creations = new LinkedHashMap<>();
    private volatile boolean closed;
    private BotRecoveryStore recoveryStore;
    @org.springframework.beans.factory.annotation.Autowired public void enableRecovery(BotRecoveryStore store){this.recoveryStore=store;}
    // Only accessed on ResourceService's existing single bounded worker.
    private final LinkedHashMap<String, Entry> entries = new LinkedHashMap<>();

    @org.springframework.beans.factory.annotation.Autowired
    public BotDownloadService(ResourceService work, BotReader reader, TelegramService telegram,
            DownloadFileReader files, DownloadRepository repository, DownloadPaths paths) {
        this(work, reader, telegram, files, repository, paths, System::nanoTime);
    }
    BotDownloadService(ResourceService work, BotReader reader, TelegramService telegram,
            DownloadFileReader files, DownloadRepository repository, DownloadPaths paths, LongSupplier clock) {
        this.work=work;this.reader=reader;this.telegram=telegram;this.files=files;this.repository=repository;this.paths=paths;this.clock=clock;
    }
    public record Button(String id, String text, String kind, String messageId, int row, int column, boolean supported) { }
    public record Message(String id, String text, List<Media> media, List<Button> buttons) { }
    public record WaitInfo(int waitSeconds,int timeoutSeconds,long elapsedMs,long quietMs,long remainingMs,boolean progressObserved,boolean timedOut) { }
    public record View(String id,long revision,BotReader.Target bot,List<Message> messages,List<Media> media,
            String controlMessageId,String recommendedButtonId,String paginationStatus,Integer currentPage,Integer totalPages,
            String state,String warning,String nextHistoryCursor,boolean historyEnd,@com.fasterxml.jackson.annotation.JsonProperty("wait") WaitInfo waitInfo,boolean recoveryAvailable,long cooldownMs) { }
    public record Open(String source,String recoveryRequest,Integer groupIntervalSeconds) {
        public Open(String source,String recoveryRequest){this(source,recoveryRequest,null);}
        public Open(String source){this(source,null);}@Override public String toString(){return "BotOpen[redacted]";} }
    public record Position(long revision) { }
    public record Control(long revision,String messageId) { }
    public record Press(String operationId,long revision,String buttonId,Integer waitSeconds,Integer timeoutSeconds) {
        public Press(String operationId,long revision,String buttonId){this(operationId,revision,buttonId,null,null);}
        @Override public String toString(){return "BotPress[redacted]";}
    }
    public record WaitRequest(long revision,Integer waitSeconds,Integer timeoutSeconds) { }
    public record Create(String operationId,String sourceId,long revision,List<String> mediaKeys,String targetDirectory) {
        public Create { if(mediaKeys!=null)mediaKeys=Collections.unmodifiableList(new ArrayList<>(mediaKeys)); }
        @Override public String toString(){return "BotDownloadCreate[redacted]";}
    }
    public record Lookup(TaskView task) { }
    public record Preparation(String operationId,String state,TaskView task,String error) { }
    private record Session(String account,long generation) { }
    private record Selection(Post post,List<Media> media,Path root,Map<String,FrozenFile> observedFiles,String request) {
        Selection { media=List.copyOf(media);observedFiles=Map.copyOf(observedFiles); }
    }
    private static final class Creation {
        final Session session; final String operation,fingerprint;
        final CompletableFuture<Creation> accepted=new CompletableFuture<>();
        final CompletableFuture<TaskView> completed=new CompletableFuture<>();
        volatile Preparation receipt; volatile long settled; volatile boolean finished;
        Throwable uncertain;
        Creation(Session session,String operation,String fingerprint){this.session=session;this.operation=operation;this.fingerprint=fingerprint;receipt=new Preparation(operation,"PREPARING",null,null);}
    }
    private record Grant(String messageId,BotReader.Button raw,Button view) { }
    private record ReplyBoundary(String control,String controlFingerprint,String newestMessage) { }
    private record WaitSettings(int waitSeconds,int timeoutSeconds) { }
    private record GroupStep(java.math.BigInteger target, java.math.BigInteger total) { }
    private static final class Waiting {
        final GroupStep group;
        String groupReceipt;
        final String control,newestMessage;
        final Map<String,String> seenMedia;
        final Map<String,String> seenEnds=new HashMap<>();
        String controlFingerprint;
        int waitSeconds,timeoutSeconds;
        long startedAt,quietSince;
        boolean progressObserved,timedOut;
        Waiting(String control,String controlFingerprint,Map<String,String> media,String newestMessage,WaitSettings settings,long now,GroupStep group){
            this.group=group;
            this.control=control;this.controlFingerprint=controlFingerprint;this.seenMedia=new HashMap<>(media);this.newestMessage=newestMessage;
            restart(settings,now);
        }
        void restart(WaitSettings settings,long now){waitSeconds=settings.waitSeconds();timeoutSeconds=settings.timeoutSeconds();startedAt=now;quietSince=now;timedOut=false;}
    }
    private static final class Entry {
        final String id=UUID.randomUUID().toString(); final Session session; final BotReader.Target target;
        final LinkedHashMap<String,Media> media=new LinkedHashMap<>();
        final LinkedHashMap<String,FrozenFile> observedFiles=new LinkedHashMap<>();
        final Map<String,String> operations=new HashMap<>();
        final Set<String> clicked=new HashSet<>();
        Map<String,Grant> grants=new HashMap<>();List<Message> messages=List.of();
        Map<String,BotPagination.Result> pagination=new HashMap<>();
        long revision=1,touched;String signature="",windowCursor,historyCursor,control,state="READY",warning,newestMessage="0";
        boolean historyEnd;
        int groupIntervalSeconds;
        Cooldown openingCooldown;
        long cooldownAtLastView;
        Waiting waiting;
        ReplyBoundary boundary;
        String scopeLower,initialUpper,requestBoundary,openingHead,appendAfter,resourceRequest;
        final Set<String> admittedMessages=new HashSet<>();
        Entry(Session session,BotReader.Target target,long now){this.session=session;this.target=target;this.touched=now;}
    }
    private Session capture(){return new Session(telegram.accountId(),telegram.sessionGeneration());}
    private void current(Session session){if(!Objects.equals(session.account(),telegram.accountId())||session.generation()!=telegram.sessionGeneration())throw new IllegalArgumentException("账号或会话已变化，请重新打开机器人预览");}
    private <T> CompletableFuture<T> submit(Session session,Supplier<T> action){return work.readWork(()->{current(session);var result=action.get();current(session);return result;});}
    private static boolean uuid(String value){return value!=null&&value.matches("[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}");}
    private static boolean positive(String value){return value!=null&&value.matches("[1-9][0-9]{0,18}")&&new java.math.BigInteger(value).bitLength()<64;}
    private void prune(){long now=clock.getAsLong();entries.values().removeIf(e->elapsedMillis(now,e.touched)-e.cooldownAtLastView>=TTL_MILLIS);}
    private Entry entry(String id,Session session){prune();Entry e=entries.get(id);if(e==null||!e.session.equals(session))throw new IllegalArgumentException("机器人预览已过期，请重新读取会话");e.touched=clock.getAsLong();return e;}
    private static void revision(Entry e,long expected){if(expected!=e.revision)throw new IllegalArgumentException("预览已变化，请先刷新并核对机器人回复");}
    private static WaitSettings settings(Integer wait,Integer timeout,Waiting previous){
        int quiet=wait==null?(previous==null?5:previous.waitSeconds):wait;
        int limit=timeout==null?(previous==null?120:previous.timeoutSeconds):timeout;
        if(quiet<2||quiet>60||limit<15||limit>300||limit<2*quiet)throw new IllegalArgumentException("缓冲时间应为2至60秒，总等待时间应为15至300秒且至少为缓冲时间的两倍");
        return new WaitSettings(quiet,limit);
    }
    private static long elapsedMillis(long now,long start){return Math.max(0,now-start)/1_000_000;}
    private void timeout(Entry e,long now){
        if(e.waiting!=null&&!e.waiting.timedOut&&elapsedMillis(now,e.waiting.startedAt)>=e.waiting.timeoutSeconds*1000L){
            e.waiting.timedOut=true;e.warning="等待机器人回复已超时，已保留读取结果。可继续等待或手动核对，不会自动重复翻页。";e.revision++;
        }
    }

    public CompletableFuture<View> open(Open input){
        return open(input,null);
    }
    public record RecoveryRequest(String request){@Override public String toString(){return "BotRecoveryRequest[redacted]";}}
    public CompletableFuture<TaskView> updateRecovery(String taskId,RecoveryRequest input){
        if(!uuid(taskId)||input==null)throw new IllegalArgumentException("任务资源入口参数无效");
        BotRecoveryStore.validateRequest(input.request());Session session=capture();
        return submit(session,()->{
            if(recoveryStore==null)throw new IllegalArgumentException("机器人资源恢复尚未就绪");
            Task task=repository.task(session.account(),taskId);var identity=BotRecoveryStore.bot(task.post()).split(":");
            if(!Set.of("PAUSED","FAILED").contains(task.state()))throw new IllegalArgumentException("请等待任务停止后再修改资源入口");
            var target=new BotReader.Target(task.post().channelId(),identity[0],task.post().channelTitle());
            String request=reader.normalizeRecoveryRequest(target,input.request(),session.generation());current(session);
            recoveryStore.replaceRequest(task,request,()->current(session));return repository.view(repository.task(session.account(),taskId));
        });
    }
    public CompletableFuture<View> openRecovery(String source,String requestBoundary){return open(new Open(source),requestBoundary);}
    private CompletableFuture<View> open(Open input,String recoveryBoundary){
        if(input==null||input.source()==null||input.source().isBlank()||input.source().length()>2048)throw new IllegalArgumentException("请填写机器人用户名、链接或会话ID");
        int groupInterval=input.groupIntervalSeconds()==null?DEFAULT_GROUP_INTERVAL_SECONDS:input.groupIntervalSeconds();
        if(groupInterval<1||groupInterval>300)throw new IllegalArgumentException("分组翻页间隔应为1至300秒");
        if(input.recoveryRequest()!=null&&!input.recoveryRequest().isBlank())BotRecoveryStore.validateRequest(input.recoveryRequest());
        Session session=capture();return submit(session,()->{
            BotReader.Target target=reader.open(input.source(),session.generation());current(session);
            if(recoveryBoundary!=null)reader.validateRecoveryBoundary(target,recoveryBoundary,session.generation());
            var observed=reader.history(target,null,session.generation());current(session);
            if(recoveryBoundary!=null&&observed.requestBoundary()!=null&&!recoveryBoundary.equals(observed.requestBoundary()))throw new IllegalArgumentException("机器人会话已切换到其他资源");
            var snapshot=recoveryBoundary==null?observed:new BotReader.Snapshot(observed.target(),observed.messages(),observed.historyEnd(),observed.nextCursor(),recoveryBoundary);
            var scope=BotReplyScope.initial(snapshot.messages().stream().map(message->new BotReplyScope.Message(message.ref().messageId(),message.text(),
                    message.buttons().stream().map(button->new BotPagination.InputButton(button.row()+":"+button.column(),button.text(),"CALLBACK".equals(button.type()))).toList(),!message.media().isEmpty())).toList(),snapshot.requestBoundary());
            if(!"CURRENT_PAGE".equals(scope.status()))throw new IllegalArgumentException(scope.reason());
            Entry e=new Entry(session,target,clock.getAsLong());e.scopeLower=scope.lowerExclusiveId();e.initialUpper=scope.upperInclusiveId();e.requestBoundary=snapshot.requestBoundary();e.openingHead=head(snapshot);
            if(recoveryStore!=null){
                // open() accepts query parameters only on a complete private resource link.
                // Keep that explicit entrance instead of replacing it with chat history's /start.
                String original=input.source().contains("?")?reader.normalizeRecoveryRequest(target,input.source().strip(),session.generation()):null;
                String explicit=input.recoveryRequest()!=null&&!input.recoveryRequest().isBlank()?reader.normalizeRecoveryRequest(target,input.recoveryRequest(),session.generation()):null;
                if(original!=null&&explicit!=null&&!original.equals(explicit))throw new IllegalArgumentException("原资源链接与补填口令指向不同资源，请核对后重新读取");
                e.resourceRequest=original!=null?original:explicit!=null?explicit:reader.captureRequest(target,snapshot.requestBoundary(),session.generation());
            }
            var initial=snapshot.messages().stream().filter(message->after(message.ref().messageId(),scope.lowerExclusiveId())&&!after(message.ref().messageId(),scope.upperInclusiveId())).toList();
            initial.forEach(message->e.admittedMessages.add(message.ref().messageId()));
            applyScoped(e,new BotReader.Snapshot(snapshot.target(),initial,true,null,snapshot.requestBoundary()));
            e.groupIntervalSeconds=groupInterval;
            if(groupStep(e)!=null)e.openingCooldown=new Cooldown(clock.getAsLong(),TimeUnit.SECONDS.toMillis(groupInterval));
            if(scope.requestWindow())e.warning=scope.reason();
            prune();while(entries.size()>=4)entries.remove(entries.keySet().iterator().next());entries.put(e.id,e);return view(e);
        });
    }
    public CompletableFuture<View> refresh(String id){Session session=capture();return submit(session,()->{
        Entry e=entry(id,session);
        long now=clock.getAsLong();timeout(e,now);
        if(e.waiting!=null&&elapsedMillis(now,e.waiting.startedAt)<e.waiting.waitSeconds*1000L)return view(e);
        var snapshot=reader.history(e.target,null,session.generation());current(session);applyScoped(e,snapshot);
        now=clock.getAsLong();timeout(e,now);
        if(!"READY".equals(e.state)&&e.waiting!=null){
            observeProgress(e,now);
            if(!e.waiting.timedOut&&(e.waiting.group==null||e.waiting.groupReceipt!=null)&&e.waiting.progressObserved&&elapsedMillis(now,e.waiting.quietSince)>=e.waiting.waitSeconds*1000L){
                e.state="READY";e.waiting=null;e.warning=null;e.revision++;
            }
        }
        return view(e);
    });}
    /** Reopens only the observation window. It never invokes or replays a bot callback. */
    public CompletableFuture<View> waitForReply(String id,WaitRequest input){
        if(input==null)throw new IllegalArgumentException("等待设置无效");
        Session session=capture();return submit(session,()->{
            Entry e=entry(id,session);revision(e,input.revision());
            if(!Set.of("WAITING","NEEDS_REVIEW").contains(e.state)||e.waiting==null)throw new IllegalArgumentException("当前没有需要继续等待的机器人翻页");
            var settings=settings(input.waitSeconds(),input.timeoutSeconds(),e.waiting);
            e.waiting.restart(settings,clock.getAsLong());e.warning="已重新开始等待机器人回复，不会再次点击翻页按钮。";e.revision++;return view(e);
        });
    }
    public CompletableFuture<View> older(String id,Position input){
        throw new IllegalArgumentException("机器人下载只读取本次资源，不读取以前的聊天历史");
    }
    public CompletableFuture<View> control(String id,Control input){
        throw new IllegalArgumentException("分页消息由本次读取绑定，请重新读取机器人当前页／组");
    }
    public CompletableFuture<View> press(String id,Press input){
        return press(id,input,null);
    }
    public CompletableFuture<View> press(String id,Press input,Runnable guard){
        var readerEntered=new java.util.concurrent.atomic.AtomicBoolean();
        try{return press(id,input,guard,readerEntered);}
        catch(RuntimeException failure){if(guard!=null&&!readerEntered.get())throw new BotReader.OperationNotInvoked(failure);throw failure;}
    }
    private CompletableFuture<View> press(String id,Press input,Runnable guard,java.util.concurrent.atomic.AtomicBoolean readerEntered){
        if(input==null||!uuid(input.operationId())||!uuid(input.buttonId()))throw new IllegalArgumentException("翻页操作标识无效");
        var settings=settings(input.waitSeconds(),input.timeoutSeconds(),null);
        Session session=capture();var result=submit(session,()->{
            if(guard!=null)guard.run();
            Entry e=entry(id,session);String identity=input.revision()+":"+input.buttonId()+":"+settings.waitSeconds()+":"+settings.timeoutSeconds();String old=e.operations.get(input.operationId());
            if(old!=null){if(!old.equals(identity))throw new IllegalArgumentException("相同翻页操作的参数已变化");return view(e);}
            revision(e,input.revision());Grant grant=e.grants.get(input.buttonId());
            if(!"READY".equals(e.state)||grant==null||!grant.view().supported()||!Objects.equals(e.control,grant.messageId()))throw new IllegalArgumentException("请选择当前分页消息中可用的按钮，待核对时不能重复点击");
            long remaining=cooldownRemaining(e,clock.getAsLong());
            if(remaining>0){
                if(guard!=null)throw new BotReader.RetryableRefusal("等待机器人翻页间隔",remaining);
                e.operations.put(input.operationId(),identity);
                return view(e);
            }
            // Freeze a latest-message barrier without admitting older or unrequested replies as this resource.
            var barrier=reader.history(e.target,null,session.generation());current(session);
            var scopedBarrier=scoped(e,barrier);
            Entry baseline=new Entry(session,e.target,clock.getAsLong());apply(baseline,scopedBarrier);
            var group=Objects.equals(input.buttonId(),e.pagination.get(e.control).nextButtonId())?groupStep(e):null;
            if(group!=null&&baseline.control!=null&&after(baseline.control,e.control)){
                applyScoped(e,barrier);throw new IllegalArgumentException("机器人已返回新的分组，请刷新后继续");
            }
            if(baseline.messages.stream().anyMatch(message->message.id().equals(e.control))&&!controlFingerprint(e,e.control).equals(controlFingerprint(baseline,e.control))){
                applyScoped(e,barrier);throw new IllegalArgumentException("所选机器人分页位置已经变化，请刷新回复并重新选择按钮");
            }
            var seenMedia=versions(e);seenMedia.putAll(versions(baseline));
            String newest=max(e.newestMessage,head(barrier));
            String action=controlFingerprint(e,e.control)+":"+DownloadPaths.hash(new TreeMap<>(seenMedia).toString())+":"+grant.raw().row()+":"+grant.raw().column();
            if(e.clicked.contains(action))throw new IllegalArgumentException("本轮回复的这个按钮已经点过，请读取新回复后继续");
            // Intent precedes the only callback invocation. Unknown outcomes are never automatically replayed.
            String fingerprint=baseline.messages.stream().anyMatch(m->m.id().equals(e.control))?controlFingerprint(baseline,e.control):controlFingerprint(e,e.control);
            var previousBoundary=e.boundary;
            String previousAppendAfter=e.appendAfter;
            e.operations.put(input.operationId(),identity);e.clicked.add(action);e.boundary=new ReplyBoundary(e.control,fingerprint,newest);e.waiting=new Waiting(e.control,fingerprint,seenMedia,newest,settings,clock.getAsLong(),group);e.state="NEEDS_REVIEW";e.warning="翻页结果待核对，请读取机器人回复，不会自动重复点击。";e.revision++;
            e.appendAfter=newest;
            try{
                readerEntered.set(true);
                if(guard==null)reader.press(e.target,grant.messageId(),grant.raw(),session.generation());
                else reader.press(e.target,grant.messageId(),grant.raw(),session.generation(),guard,e.requestBoundary);
                current(session);
                e.waiting.restart(settings,clock.getAsLong());e.state="WAITING";e.warning="已请求翻页，正在等待机器人回复及媒体稳定。";
            }catch(BotReader.RetryableRefusal refused){
                e.clicked.remove(action);e.boundary=previousBoundary;e.appendAfter=previousAppendAfter;e.waiting=null;e.state="READY";
                e.warning=refused.getMessage();
                if(refused.minimumDelayMillis()>0)setBotCooldown(e,refused.minimumDelayMillis());
                if(guard!=null||refused.minimumDelayMillis()==0){e.operations.remove(input.operationId());throw refused;}
            }
            catch(RuntimeException cause){current(session);e.waiting.restart(settings,clock.getAsLong());e.state="NEEDS_REVIEW";e.warning="机器人翻页结果未确认，已开始等待回复核对，不会自动重试。";}
            finally{if(group!=null)setBotCooldown(e,TimeUnit.SECONDS.toMillis(e.groupIntervalSeconds));}
            return view(e);
        });
        return result.exceptionally(failure->{
            Throwable cause=failure;while(cause instanceof CompletionException&&cause.getCause()!=null)cause=cause.getCause();
            if(guard!=null&&!readerEntered.get())throw new BotReader.OperationNotInvoked(cause instanceof RuntimeException runtime?runtime:new IllegalArgumentException("分页准备未完成"));
            if(cause instanceof RuntimeException runtime)throw runtime;
            throw new IllegalArgumentException("机器人分页结果待核对");
        });
    }
    private static boolean after(String id,String lower){return new java.math.BigInteger(id).compareTo(new java.math.BigInteger(lower))>0;}
    private static String max(String first,String second){return after(first,second)?first:second;}
    private static String head(BotReader.Snapshot snapshot){
        String head="0";for(var message:snapshot.messages())head=max(head,message.ref().messageId());return head;
    }
    private BotReader.Snapshot scoped(Entry e,BotReader.Snapshot snapshot){
        if(snapshot==null||!e.target.equals(snapshot.target()))throw new IllegalArgumentException("机器人回复身份无法确认");
        String request=snapshot.requestBoundary();
        if(request!=null&&(!positive(request)||after(request,e.requestBoundary==null?e.openingHead:e.requestBoundary))){
            entries.remove(e.id);
            throw new IllegalArgumentException("机器人已收到另一次请求，请重新读取当前页／组");
        }
        var messages=snapshot.messages().stream().filter(message->after(message.ref().messageId(),e.scopeLower)
                &&(e.admittedMessages.contains(message.ref().messageId())||e.appendAfter==null&&!after(message.ref().messageId(),e.initialUpper)
                ||e.appendAfter!=null&&after(message.ref().messageId(),e.appendAfter))).toList();
        return new BotReader.Snapshot(snapshot.target(),messages,true,null,request);
    }
    private void applyScoped(Entry e,BotReader.Snapshot snapshot){
        var projected=scoped(e,snapshot);apply(e,projected);
        projected.messages().forEach(message->e.admittedMessages.add(message.ref().messageId()));
    }
    private static Set<String> ends(Entry e){return e.pagination.entrySet().stream().filter(v->"END".equals(v.getValue().status())).map(Map.Entry::getKey).collect(java.util.stream.Collectors.toUnmodifiableSet());}
    private static String controlFingerprint(Entry e,String control){
        var body=new StringBuilder(control==null?"":control);var pagination=e.pagination.get(control);
        if(pagination!=null)body.append(':').append(pagination.status()).append(':').append(pagination.exactCurrent()).append(':').append(pagination.exactTotal());
        var navigation=new ArrayList<String>();
        e.messages.stream().filter(m->m.id().equals(control)).findFirst().ifPresent(m->{for(var button:m.buttons()){
            if(!Set.of("NEXT","WINDOW","PAGE","PREVIOUS").contains(button.kind()))continue;
            var grant=e.grants.get(button.id());
            navigation.add(button.kind()+":"+button.text().length()+":"+button.text()+":"+(grant==null?"":Base64.getEncoder().encodeToString(grant.raw().data())));
        }});
        // Advertising rows may move the navigation without changing its meaning. Native still verifies exact positions.
        Collections.sort(navigation);for(String button:navigation)body.append('|').append(button);
        return DownloadPaths.hash(body.toString());
    }
    private static Map<String,String> versions(Entry e){
        var versions=new HashMap<String,String>();
        for(var media:e.media.values())versions.put(media.key(),mediaVersion(e,media));
        return versions;
    }
    private static String mediaVersion(Entry e,Media media){var captured=e.observedFiles.get(media.key());return DownloadPaths.hash(media.type()+"\n"+media.size()+"\n"+media.fileName()+"\n"+(captured==null?"":captured.uniqueId()));}
    // These bots send the numbered keyboard in a separate receipt after each group's media.
    private static GroupStep groupStep(Entry e){
        var page=e.pagination.get(e.control);
        if(page==null||page.nextButtonId()==null||page.exactTotal()==null)return null;
        var grant=e.grants.get(page.nextButtonId());
        if(!"NEXT".equals(grant.view().kind())||!grant.raw().text().matches("(?s).*下一[组組].*"))return null;
        if(e.messages.stream().noneMatch(m->m.id().equals(e.control)&&m.media().isEmpty()))return null;
        return page.buttons().stream().filter(b->b.id().equals(page.nextButtonId())&&b.exactPage()!=null)
                .map(b->new GroupStep(b.exactPage(),page.exactTotal())).findFirst().orElse(null);
    }
    private long cooldownRemaining(Entry e,long now){
        var shared=botCooldowns.get(new BotKey(e.session.account(),e.target.chatId()));
        return Math.max(shared==null?0:shared.remaining(now),e.openingCooldown==null?0:e.openingCooldown.remaining(now));
    }
    private void setBotCooldown(Entry e,long millis){
        long now=clock.getAsLong();
        botCooldowns.values().removeIf(value->value.remaining(now)==0);
        var key=new BotKey(e.session.account(),e.target.chatId());
        var previous=botCooldowns.get(key);
        if(previous==null||previous.remaining(now)<millis)botCooldowns.put(key,new Cooldown(now,millis));
    }
    private static void observeProgress(Entry e,long now){
        Waiting waiting=e.waiting;boolean changed=false;
        // Only this successfully read window proves a version observation. Older retained grants may be stale.
        for(var message:e.messages)for(var media:message.media()){
            String version=mediaVersion(e,media);
            if(!Objects.equals(waiting.seenMedia.put(media.key(),version),version))changed=true;
        }
        var control=e.pagination.get(waiting.control);
        boolean paginationVisible=control!=null&&(!"UNKNOWN".equals(control.status())||control.buttons().stream().anyMatch(button->Set.of("NEXT","WINDOW","PAGE","PREVIOUS").contains(button.kind())));
        if(paginationVisible&&e.messages.stream().anyMatch(m->m.id().equals(waiting.control))){
            String fingerprint=controlFingerprint(e,waiting.control);
            if(!fingerprint.equals(waiting.controlFingerprint)){changed=true;waiting.controlFingerprint=fingerprint;}
        }
        if(waiting.group!=null){
            var page=e.pagination.get(e.control);
            String receipt=null;
            if(page!=null&&(Objects.equals(e.control,waiting.control)||after(e.control,waiting.newestMessage))
                    &&waiting.group.total().equals(page.exactTotal())){
                boolean last=waiting.group.target().equals(waiting.group.total());
                if(last&&"END".equals(page.status())&&(page.exactCurrent()==null||waiting.group.target().equals(page.exactCurrent()))
                        ||!last&&waiting.group.target().equals(page.exactCurrent())&&groupStep(e)!=null)
                    receipt=controlFingerprint(e,e.control);
            }
            if(!Objects.equals(receipt,waiting.groupReceipt)){waiting.groupReceipt=receipt;changed=true;}
        }
        for(String id:ends(e))if(new java.math.BigInteger(id).compareTo(new java.math.BigInteger(waiting.newestMessage))>0){
            String fingerprint=controlFingerprint(e,id);
            if(!Objects.equals(waiting.seenEnds.put(id,fingerprint),fingerprint))changed=true;
        }
        // Missing old messages in a short/newer window do not count as changes or deletion evidence.
        if(changed){waiting.progressObserved=true;waiting.quietSince=now;}
    }
    private static boolean eligibleController(Entry e,String id){
        if(e.boundary==null||!"END".equals(e.pagination.get(id).status()))return true;
        return new java.math.BigInteger(id).compareTo(new java.math.BigInteger(e.boundary.newestMessage()))>0
                ||id.equals(e.boundary.control())&&!controlFingerprint(e,id).equals(e.boundary.controlFingerprint());
    }
    private static String signature(BotReader.Snapshot snapshot,Map<String,FrozenFile> observedFiles){
        var text=new StringBuilder(snapshot.target().chatId());
        for(var message:snapshot.messages()){
            text.append('\n').append(message.ref().messageId()).append(':').append(message.text());
            for(var media:message.media()){
                text.append('|').append(media.key()).append(':').append(media.type()).append(':').append(media.size()).append(':').append(media.fileName()).append(':').append(media.caption());
                var captured=observedFiles.get(media.key());if(captured!=null)text.append(':').append(captured.uniqueId());
            }
            for(var button:message.buttons())text.append('|').append(button.row()).append(':').append(button.column()).append(':').append(button.text()).append(':').append(button.type()).append(':').append(Base64.getEncoder().encodeToString(button.data()==null?new byte[0]:button.data()));
        }
        return DownloadPaths.hash(text.toString());
    }
    private void apply(Entry e,BotReader.Snapshot snapshot){
        if(snapshot==null||!e.target.equals(snapshot.target())||snapshot.messages()==null||snapshot.messages().size()>50)throw new IllegalArgumentException("机器人回复身份无法确认");
        if(snapshot.nextCursor()!=null&&!positive(snapshot.nextCursor()))throw new IllegalArgumentException("机器人历史游标无效");
        var observed=new LinkedHashMap<>(e.media);var observedFiles=new LinkedHashMap<>(e.observedFiles);var messages=new ArrayList<Message>();var grants=new HashMap<String,Grant>();var pagination=new HashMap<String,BotPagination.Result>();
        var messageIds=new HashSet<String>();int buttons=0;
        for(var raw:snapshot.messages()){
            if(raw.ref()==null||!e.target.chatId().equals(raw.ref().chatId())||!positive(raw.ref().messageId())||!messageIds.add(raw.ref().messageId())||raw.text()==null||raw.text().length()>8192||raw.buttons().size()>100)throw new IllegalArgumentException("机器人消息范围无法确认");
            var rawById=new LinkedHashMap<String,BotReader.Button>();var candidates=new ArrayList<BotPagination.InputButton>();
            for(var button:raw.buttons()){
                if(++buttons>100||button.text()==null||button.text().length()>512)throw new IllegalArgumentException("本页机器人按钮过多，请选择更小的会话范围");
                String key=UUID.randomUUID().toString();rawById.put(key,button);candidates.add(new BotPagination.InputButton(key,button.text(),"CALLBACK".equals(button.type())));
            }
            var result=BotPagination.analyze(raw.text(),candidates);pagination.put(raw.ref().messageId(),result);
            var projected=new ArrayList<Button>();
            for(var classification:result.buttons()){
                var button=rawById.get(classification.id());boolean supported="CALLBACK".equals(button.type())&&!"UNSUPPORTED".equals(classification.kind());
                var dto=new Button(classification.id(),button.text(),classification.kind(),raw.ref().messageId(),button.row(),button.column(),supported);
                projected.add(dto);grants.put(dto.id(),new Grant(raw.ref().messageId(),button,dto));
            }
            // A present message without a fresh downloadable capture can have become secret, ephemeral or another content type.
            // Only messages absent from a bounded history window retain their previous trusted capture.
            observedFiles.entrySet().removeIf(item->item.getValue().media().message().messageId().equals(raw.ref().messageId())&&!raw.observedFiles().containsKey(item.getKey()));
            for(var media:raw.media()){
                if(media==null||media.message()==null||!"BOT".equals(media.source())||!e.target.chatId().equals(media.message().chatId())||!raw.ref().messageId().equals(media.message().messageId())||media.key()==null||media.key().isBlank())throw new IllegalArgumentException("机器人媒体归属无法确认");
                var captured=raw.observedFiles().get(media.key());
                if(captured!=null){validateCapture(media,captured);observedFiles.put(media.key(),captured);}
                observed.put(media.key(),media);
            }
            if(raw.observedFiles().keySet().stream().anyMatch(key->raw.media().stream().noneMatch(media->media.key().equals(key))))throw new IllegalArgumentException("机器人文件快照不属于本次已观察媒体");
            messages.add(new Message(raw.ref().messageId(),raw.text(),List.copyOf(raw.media()),List.copyOf(projected)));
        }
        String nextSignature=signature(snapshot,observedFiles);
        e.observedFiles.clear();e.observedFiles.putAll(observedFiles);
        if(!nextSignature.equals(e.signature)||!Objects.equals(e.historyCursor,snapshot.nextCursor())||e.historyEnd!=snapshot.historyEnd()){
            e.media.clear();e.media.putAll(observed);e.messages=List.copyOf(messages);e.grants=grants;e.pagination=pagination;
            e.signature=nextSignature;e.historyCursor=snapshot.nextCursor();e.historyEnd=snapshot.historyEnd();e.revision++;
            for(var message:messages)if(new java.math.BigInteger(message.id()).compareTo(new java.math.BigInteger(e.newestMessage))>0)e.newestMessage=message.id();
            // Newest explicit terminal/progress message wins; unrelated advert/menu messages are not the controller.
            e.control=messages.stream().filter(m->eligibleController(e,m.id())&&!"UNKNOWN".equals(pagination.get(m.id()).status())).max(Comparator.comparing(m->new java.math.BigInteger(m.id()))).map(Message::id)
                .orElseGet(()->messages.stream().filter(m->eligibleController(e,m.id())&&m.buttons().stream().anyMatch(Button::supported)).max(Comparator.comparing(m->new java.math.BigInteger(m.id()))).map(Message::id).orElse(null));
        }
    }
    private View view(Entry e){
        long now=clock.getAsLong();timeout(e,now);Waiting waiting=e.waiting;
        WaitInfo wait=waiting==null?null:new WaitInfo(waiting.waitSeconds,waiting.timeoutSeconds,elapsedMillis(now,waiting.startedAt),
                waiting.progressObserved?elapsedMillis(now,waiting.quietSince):0,Math.max(0,waiting.timeoutSeconds*1000L-elapsedMillis(now,waiting.startedAt)),waiting.progressObserved,waiting.timedOut);
        var page=e.control==null?null:e.pagination.get(e.control);
        Integer at=page==null?null:page.current(),total=page==null?null:page.total();
        if(at!=null&&total!=null&&at>total){at=null;total=null;}
        String status=page==null?"UNKNOWN":page.status();if(waiting!=null&&"END".equals(status))status="UNKNOWN";
        e.cooldownAtLastView=cooldownRemaining(e,now);
        return new View(e.id,e.revision,e.target,e.messages,List.copyOf(e.media.values()),e.control,page==null||waiting!=null?null:page.nextButtonId(),status,at,total,e.state,e.warning,e.historyCursor,e.historyEnd,wait,e.resourceRequest!=null&&!e.resourceRequest.isBlank(),e.cooldownAtLastView);
    }
    /** Compatibility route: shares the same operation as the short asynchronous preparation API. */
    public CompletableFuture<TaskView> create(Create input){return creation(input).completed;}
    public CompletableFuture<Preparation> prepare(Create input){return creation(input).accepted.thenApply(value->{outcomeCurrent(value.session);return value.receipt;});}
    private void outcomeCurrent(Session session){
        try{current(session);}catch(RuntimeException changed){throw new IllegalStateException("下载准备结果尚未确认，请保留原操作号核对，不要重新创建",changed);}
    }
    private Creation creation(Create input){
        if(input==null||!uuid(input.operationId())||!uuid(input.sourceId())||input.mediaKeys()==null||input.mediaKeys().isEmpty()||new HashSet<>(input.mediaKeys()).size()!=input.mediaKeys().size()||input.mediaKeys().stream().anyMatch(k->k==null||k.isBlank()||k.length()>512))throw new IllegalArgumentException("请选择已读取的机器人媒体，不可重复选择");
        Session session=capture();Path root=paths.root(input.targetDirectory());
        String fingerprint=DownloadPaths.hash("BOT\n"+input.sourceId()+"\n"+input.revision()+"\n"+String.join("\n",input.mediaKeys())+"\n"+DownloadPaths.key(root));
        var previous=repository.byOperation(session.account(),input.operationId());
        if(previous!=null){
            if(!fingerprint.equals(previous.fingerprint()))throw new IllegalArgumentException("相同操作的下载参数已变化");
            outcomeCurrent(session);var existing=new Creation(session,input.operationId(),fingerprint);var view=repository.view(previous);
            settlePersisted(session.account(),input.operationId(),previous.fingerprint(),view);finishCreation(existing,view,null);return existing;
        }
        final Creation creation;
        synchronized(creations){
            pruneCreations();
            var existing=creations.get(creationKey(session.account(),input.operationId()));
            if(existing!=null){
                if(!fingerprint.equals(existing.fingerprint))throw new IllegalArgumentException("相同操作的下载参数已变化");
                outcomeCurrent(session);return existing;
            }
            if(closed)throw new IllegalArgumentException("项目正在关闭，尚未开始下载准备");
            creation=new Creation(session,input.operationId(),fingerprint);creations.put(creationKey(session.account(),input.operationId()),creation);
        }
        // Only snapshot capture uses the shared serial resource reader. Native file checks run separately.
        try{work.readWork(()->selection(input,session,root)).whenComplete((selection,failure)->{
            if(failure!=null){finishCreation(creation,null,failure);return;}
            try{preparationWorker.execute(()->runCreation(creation,selection));creation.accepted.complete(creation);}
            catch(RejectedExecutionException full){finishCreation(creation,null,new IllegalArgumentException("下载准备队列已满或项目正在关闭，请等待其他准备完成后重新选择下载"));}
        });}catch(RuntimeException failure){finishCreation(creation,null,failure);}
        return creation;
    }
    private Selection selection(Create input,Session session,Path root){
        current(session);
        Entry e=entry(input.sourceId(),session);revision(e,input.revision());
        var selected=input.mediaKeys().stream().map(k->{Media media=e.media.get(k);if(media==null)throw new IllegalArgumentException("媒体不属于本次已观察范围");return media;}).toList();
        String anchor=e.control==null?selected.getFirst().message().messageId():e.control;
        String title=e.control==null?e.target.title():e.messages.stream().filter(m->m.id().equals(e.control)).map(Message::text).findFirst().orElse(e.target.title());
        if(title.isBlank())title=e.target.title();String shortTitle=title.lines().findFirst().orElse(title);if(shortTitle.length()>160)shortTitle=shortTitle.substring(0,160);
        var post=new Post("bot:"+e.target.botUserId()+":"+e.target.chatId()+":"+anchor,session.account(),e.target.chatId(),e.target.title(),anchor,shortTitle,title,null,selected.stream().map(Media::message).distinct().toList(),selected,null,null,List.of(),false,"PARTIAL",List.of("仅下载本次明确选择的机器人媒体，不代表机器人资源已经读完。"));
        var captured=new LinkedHashMap<String,FrozenFile>();for(var media:selected){var file=e.observedFiles.get(media.key());if(file!=null){validateCapture(media,file);captured.put(media.key(),file);}}
        current(session);return new Selection(post,selected,root,captured,e.resourceRequest);
    }
    private void runCreation(Creation creation,Selection selection){
        try{
            creationCurrent(creation);
            var frozen=selection.observedFiles().isEmpty()?files.freeze(selection.post(),selection.media(),creation.session.generation())
                    :files.freezeObservedBot(selection.post(),selection.media(),selection.observedFiles(),creation.session.generation());
            creationCurrent(creation);validateFrozen(selection.media(),selection.observedFiles(),frozen);
            // A terminal refusal and the local commit are mutually exclusive. No native RPC holds this lock.
            synchronized(creation){
                if(creation.finished)return;
                creationCurrent(creation);
                try{
                    var task=recoveryStore==null?repository.create(creation.session.account(),creation.operation,creation.fingerprint,selection.post(),selection.root(),frozen)
                        :repository.createBot(creation.session.account(),creation.operation,creation.fingerprint,selection.post(),selection.root(),frozen,recoveryStore,selection.request());
                    TaskView view=repository.view(task);RuntimeException contextFailure=null;
                    try{current(creation.session);}catch(RuntimeException changed){contextFailure=new IllegalStateException("下载任务可能已保存，请按原操作号核对结果，不要重新创建",changed);}
                    finishCreation(creation,view,contextFailure);
                }catch(RuntimeException uncertain){
                    creation.uncertain=uncertain;
                    reconcileCreation(creation);
                }
            }
        }catch(RuntimeException failure){synchronized(creation){if(creation.uncertain==null)finishCreation(creation,null,failure);}}
    }
    private void creationCurrent(Creation creation){
        if(closed||Thread.currentThread().isInterrupted())throw new IllegalArgumentException("下载准备已中断，请核对原操作结果后重试");
        current(creation.session);
    }
    private static boolean sameObservedMedia(Media expected,Media actual){
        return actual!=null&&"BOT".equals(actual.source())&&expected.key().equals(actual.key())&&expected.message().equals(actual.message())
                &&expected.type().equals(actual.type())&&expected.size()==actual.size()&&Objects.equals(expected.fileName(),actual.fileName());
    }
    private static void validateCapture(Media media,FrozenFile captured){
        var reference=captured.botReference();
        if(!media.equals(captured.media())||!"BOT".equals(media.source())||captured.uniqueId()==null||captured.uniqueId().isBlank()||captured.uniqueId().length()>1024
                ||captured.size()<=0||captured.size()!=media.size()||!Objects.equals(captured.fileName(),media.fileName())||reference==null||reference.fileId()<=0
                ||reference.remoteId()!=null&&(reference.remoteId().length()>8192||reference.remoteId().startsWith("http://")||reference.remoteId().startsWith("https://")))
            throw new IllegalArgumentException("机器人原文件快照与已观察媒体不符，请重新读取资源");
    }
    private static void validateFrozen(List<Media> selected,Map<String,FrozenFile> observedFiles,List<FrozenFile> frozen){
        if(frozen==null||frozen.size()!=selected.size())throw new IllegalArgumentException("所选媒体尚未全部核对，未创建下载任务，请重试");
        for(int i=0;i<selected.size();i++){
            var expected=selected.get(i);var file=frozen.get(i);var actual=file==null?null:file.media();
            if(!sameObservedMedia(expected,actual)||file.uniqueId()==null||file.uniqueId().isBlank()||file.uniqueId().length()>1024
                    ||file.size()<=0||file.size()!=expected.size()||!Objects.equals(file.fileName(),expected.fileName()))
                throw new IllegalArgumentException("源文件已变化或核对清单不完整，未创建下载任务，请刷新机器人回复后重试");
            var captured=observedFiles.get(expected.key());
            if(captured!=null&&(!captured.uniqueId().equals(file.uniqueId())||!captured.botReference().equals(file.botReference())))
                throw new IllegalArgumentException("机器人原文件身份已变化，未创建下载任务，请重新读取资源");
        }
    }
    private void finishCreation(Creation creation,TaskView task,Throwable failure){
        synchronized(creation){
            if(creation.finished)return;
            if(task!=null)creation.receipt=new Preparation(creation.operation,"READY",task,null);
            else{
                while(failure instanceof CompletionException&&failure.getCause()!=null)failure=failure.getCause();
                String error=failure instanceof IllegalArgumentException||failure instanceof IllegalStateException?failure.getMessage():null;
                if(error==null||error.isBlank())error="下载准备未完成，请核对连接和所选媒体后重试";
                creation.receipt=new Preparation(creation.operation,"FAILED",null,error);
            }
            creation.settled=clock.getAsLong();creation.finished=true;
        }
        if(failure==null)creation.completed.complete(task);else creation.completed.completeExceptionally(failure);
        creation.accepted.complete(creation);
    }
    private static String creationKey(String account,String operation){return account+"\n"+operation;}
    public record RecoverySnapshot(Post post,List<FrozenFile> files,String requestBoundary,String signature){@Override public String toString(){return "BotRecoverySnapshot[redacted]";}}
    public CompletableFuture<RecoverySnapshot> recoverySnapshot(String id,long expectedRevision){
        var session=capture();return submit(session,()->{var e=entry(id,session);revision(e,expectedRevision);
            var selected=List.copyOf(e.media.values());if(selected.isEmpty())return new RecoverySnapshot(null,List.of(),e.requestBoundary,e.signature);
            String anchor=e.control==null?selected.getFirst().message().messageId():e.control;
            var post=new Post("bot:"+e.target.botUserId()+":"+e.target.chatId()+":"+anchor,session.account(),e.target.chatId(),e.target.title(),anchor,"恢复资源","",null,selected.stream().map(Media::message).distinct().toList(),selected,null,null,List.of(),false,"PARTIAL",List.of());
            return new RecoverySnapshot(post,List.copyOf(e.observedFiles.values()),e.requestBoundary,e.signature);
        });
    }
    /** Must hold creations. Pending work has no TTL and cannot disappear while native checks run. */
    private void pruneCreations(){
        long now=clock.getAsLong();
        creations.values().removeIf(value->value.finished&&now-value.settled>=TimeUnit.MINUTES.toNanos(30));
        long settled=creations.values().stream().filter(value->value.finished).count();
        var iterator=creations.values().iterator();while(settled>128&&iterator.hasNext()){if(iterator.next().finished){iterator.remove();settled--;}}
    }
    public Preparation preparation(String operation){
        if(!uuid(operation))throw new IllegalArgumentException("下载操作标识无效");
        Session session=capture();var task=repository.byOperation(session.account(),operation);current(session);
        if(task!=null){if(!task.post().key().startsWith("bot:"))throw new IllegalArgumentException("这个操作不属于机器人下载");var view=repository.view(task);settlePersisted(session.account(),operation,task.fingerprint(),view);var result=new Preparation(operation,"READY",view,null);current(session);return result;}
        final Creation creation;
        synchronized(creations){pruneCreations();creation=creations.get(creationKey(session.account(),operation));}
        if(creation==null)return null;
        synchronized(creation){
            if(!creation.finished&&creation.uncertain!=null)reconcileCreation(creation);
            if(!creation.session.equals(session)&&!creation.finished&&creation.uncertain==null)finishCreation(creation,null,new IllegalArgumentException("账号或会话已变化，下载准备已停止，请重新读取资源"));
            current(session);return creation.receipt;
        }
    }
    private void settlePersisted(String account,String operation,String fingerprint,TaskView task){
        final Creation cached;
        synchronized(creations){cached=creations.get(creationKey(account,operation));}
        if(cached!=null&&cached.fingerprint.equals(fingerprint))finishCreation(cached,task,null);
    }
    /** Must hold creation. A failed receipt is safe only after a successful lookup proves no commit exists. */
    private void reconcileCreation(Creation creation){
        try{
            var task=repository.byOperation(creation.session.account(),creation.operation);
            if(task==null)finishCreation(creation,null,creation.uncertain);
            else if(!creation.fingerprint.equals(task.fingerprint()))throw new IllegalStateException("原操作已有其他下载参数，请保留操作号核对");
            else finishCreation(creation,repository.view(task),new IllegalStateException("下载任务已保存，请核对原操作结果",creation.uncertain));
        }catch(RuntimeException unavailable){
            // The database cannot currently confirm the outcome. Keep the operation pending and never authorize a new one.
            creation.completed.completeExceptionally(new IllegalStateException("下载创建结果尚未确认，请保留原操作号继续核对",unavailable));
            creation.accepted.complete(creation);
            throw unavailable;
        }
    }
    @PreDestroy public void close(){
        closed=true;preparationWorker.shutdownNow();
        final List<Creation> pending;
        synchronized(creations){pending=List.copyOf(creations.values());}
        for(var creation:pending)synchronized(creation){if(!creation.finished&&creation.uncertain==null)finishCreation(creation,null,new IllegalArgumentException("项目已关闭，下载准备已停止，请核对原操作结果"));}
        try{preparationWorker.awaitTermination(5,TimeUnit.SECONDS);}catch(InterruptedException interrupted){Thread.currentThread().interrupt();}
    }
    public Lookup lookup(String operation){if(!uuid(operation))throw new IllegalArgumentException("下载操作标识无效");Session session=capture();var task=repository.byOperation(session.account(),operation);current(session);if(task!=null&&!task.post().key().startsWith("bot:"))throw new IllegalArgumentException("这个操作不属于机器人下载");return new Lookup(task==null?null:repository.view(task));}
}
