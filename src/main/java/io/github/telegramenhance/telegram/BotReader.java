package io.github.telegramenhance.telegram;

import io.github.telegramenhance.library.ResourceModels.Media;
import io.github.telegramenhance.library.ResourceModels.MessageRef;
import io.github.telegramenhance.transfer.DownloadModels.FrozenFile;
import it.tdlight.jni.TdApi;
import java.net.URI;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.TimeUnit;
import java.util.function.LongSupplier;
import java.util.function.Supplier;
import org.springframework.stereotype.Service;

/** Scoped bot metadata, selected pagination, and replay of a saved resource request to its original bot. */
@Service
public class BotReader {
    interface Gateway { <R extends TdApi.Object> CompletableFuture<R> read(long session, TdApi.Function<R> request);
        default AutoCloseable observe(long session,java.util.function.Consumer<TdApi.Update> observer){return null;}
        default <R extends TdApi.Object>CompletableFuture<R> dispatch(long session,TdApi.Function<R> request,Runnable beforeNative){beforeNative.run();return read(session,request);}
    }
    // Only a standalone refusal authorizes retrying a callback. Success messages can also mention a future wait.
    private static final java.util.regex.Pattern PAGE_REFUSAL = java.util.regex.Pattern.compile(
            "[⚠⏳⏱❌\\uFE0F\\s]*(?:操作|点击|翻页|请求)(?:太快|过快|过于频繁|太频繁|频繁)(?:了)?[！!，,。\\s]*请\\s*(?:(?:等待|稍等|在)?\\s*(\\d{1,8})\\s*秒(?:钟)?后?|稍后)\\s*(?:再试|重试|再(?:次)?(?:点击|翻页))[！!。\\s]*");
    private final Gateway gateway;
    private final Supplier<String> account;
    private final LongSupplier generation,clock;

    @org.springframework.beans.factory.annotation.Autowired
    public BotReader(TelegramService telegram) {
        this(new Gateway() { public <R extends TdApi.Object> CompletableFuture<R> read(long session, TdApi.Function<R> request) {
            return telegram.readInSession(session, request);
        }public <R extends TdApi.Object>CompletableFuture<R>dispatch(long session,TdApi.Function<R> request,Runnable beforeNative){return telegram.readInSession(session,request,beforeNative);}
        public AutoCloseable observe(long session,java.util.function.Consumer<TdApi.Update> observer){
            String account=telegram.accountId();return telegram.observeSends((actual,generation,update)->{if(session==generation&&account.equals(actual))observer.accept(update);});
        } }, telegram::accountId, telegram::sessionGeneration);
    }
    BotReader(Gateway gateway, Supplier<String> account, LongSupplier generation) {
        this(gateway,account,generation,System::nanoTime);
    }
    BotReader(Gateway gateway,Supplier<String> account,LongSupplier generation,LongSupplier clock){
        this.gateway=gateway;this.account=account;this.generation=generation;this.clock=clock;
    }
    public record Target(String chatId, String botUserId, String title) {
        @Override public String toString() { return "BotTarget[redacted]"; }
    }
    public record Button(int row, int column, String text, String type, byte[] data) {
        public Button { data = data == null ? new byte[0] : data.clone(); }
        @Override public byte[] data() { return data.clone(); }
        @Override public String toString() { return "BotButton[row=" + row + ", column=" + column + ", type=" + type + "]"; }
    }
    public record Message(MessageRef ref, String text, List<Media> media, List<Button> buttons,
            @com.fasterxml.jackson.annotation.JsonIgnore Map<String,FrozenFile> observedFiles) {
        public Message(MessageRef ref,String text,List<Media> media,List<Button> buttons){this(ref,text,media,buttons,Map.of());}
        public Message { media = List.copyOf(media); buttons = List.copyOf(buttons); observedFiles=Map.copyOf(observedFiles); }
        @Override public String toString() { return "BotMessage[redacted]"; }
    }
    public record Snapshot(Target target, List<Message> messages, boolean historyEnd, String nextCursor, String requestBoundary) {
        public Snapshot { messages = List.copyOf(messages); }
        public Snapshot(Target target, List<Message> messages, boolean historyEnd, String nextCursor) { this(target, messages, historyEnd, nextCursor, null); }
        public Snapshot(Target target, List<Message> messages, boolean historyEnd) { this(target, messages, historyEnd, null, null); }
        @Override public String toString() { return "BotSnapshot[messages=" + messages.size() + "]"; }
    }
    private record Context(String account, long session, long deadline) { }

    public Target open(String source, long session) {
        var context = context(session);
        String parsed = source(source);
        TdApi.Chat chat = parsed.matches("[1-9][0-9]{0,18}")
                ? call(context, new TdApi.GetChat(id(parsed))) : call(context, new TdApi.SearchPublicChat(parsed));
        if (parsed.matches("[1-9][0-9]{0,18}") && (chat == null || chat.id != id(parsed))) throw new IllegalArgumentException("机器人会话ID与读取回执不符");
        return target(context, chat, null);
    }
    public Snapshot history(Target expected, String beforeMessageId, long session) {
        var context = context(session);
        long chatId = id(expected == null ? null : expected.chatId());
        Target current = target(context, call(context, new TdApi.GetChat(chatId)), expected);
        long cursor = beforeMessageId == null ? 0 : id(beforeMessageId);
        var history = call(context, new TdApi.GetChatHistory(chatId, cursor, 0, 50, false));
        if (history == null || history.messages == null || history.messages.length > 50) throw new IllegalArgumentException("机器人历史回执无法确认，请重新读取");
        long oldest = Long.MAX_VALUE, boundary = 0;
        for (var message : history.messages) {
            check(context);
            if (message == null || message.chatId != chatId || message.id <= 0) throw new IllegalArgumentException("机器人历史消息身份无法确认");
            if (cursor != 0 && message.id >= cursor) continue;
            oldest = Math.min(oldest, message.id);
            // Keep only an opaque ID; outgoing resource/deep-link text never enters the preview DTO.
            if (message.isOutgoing && !message.isChannelPost && message.sendingState == null
                    && message.senderId instanceof TdApi.MessageSenderUser sender && context.account().equals(Long.toString(sender.userId)))
                boundary = Math.max(boundary, message.id);
        }
        var messages = new LinkedHashMap<Long, Message>(); int buttonBudget = 100;
        for (var message : history.messages) {
            check(context);
            if (cursor != 0 && message.id >= cursor || message.id <= boundary) continue;
            if (!owned(message, current) || messages.containsKey(message.id)) continue;
            var ref = new MessageRef(current.chatId(), Long.toString(message.id), null);
            // Protected and self-destructing content is never offered as a downloadable item.
            var media = message.selfDestructType != null || message.selfDestructIn > 0 || message.ephemeralContent != null
                    ? List.<Media>of() : MediaMapper.map(context.account(), message, "BOT", ref, new ArrayList<>());
            var observedFiles=new LinkedHashMap<String,FrozenFile>();
            for(var item:media){var observed=DownloadFileReader.observeBotFile(context.account(),current,message,item);if(observed!=null)observedFiles.put(item.key(),observed);}
            var keyboard = buttonBudget == 0 ? List.<Button>of() : buttons(message);
            if (keyboard.size() > buttonBudget) keyboard = List.copyOf(keyboard.subList(0, buttonBudget));
            buttonBudget -= keyboard.size();
            messages.put(message.id, new Message(ref, MediaMapper.text(message), media, keyboard,observedFiles));
        }
        if (history.messages.length > 0 && oldest == Long.MAX_VALUE) throw new IllegalArgumentException("机器人历史游标未前进，请重新读取");
        check(context);
        return new Snapshot(current, List.copyOf(messages.values()), history.messages.length == 0,
                oldest == Long.MAX_VALUE ? null : Long.toString(oldest), boundary == 0 ? null : Long.toString(boundary));
    }
    public void press(Target expected, String messageId, Button expectedButton, long session) {
        press(expected,messageId,expectedButton,session,()->{});
    }
    public void press(Target expected,String messageId,Button expectedButton,long session,Runnable guard){
        press(expected,messageId,expectedButton,session,guard,null);
    }
    public void press(Target expected,String messageId,Button expectedButton,long session,Runnable guard,String requestBoundary){
        var invoked=new java.util.concurrent.atomic.AtomicBoolean();
        try{pressNative(expected,messageId,expectedButton,session,guard,requestBoundary,invoked);}
        catch(RuntimeException failure){if(!invoked.get())throw notInvoked(failure);throw failure;}
    }
    private void pressNative(Target expected,String messageId,Button expectedButton,long session,Runnable guard,String requestBoundary,java.util.concurrent.atomic.AtomicBoolean invoked){
        guard.run();
        var context = context(session);
        long chatId = id(expected == null ? null : expected.chatId()), message = id(messageId);
        if (expectedButton == null || !"CALLBACK".equals(expectedButton.type()) || expectedButton.row() < 0 || expectedButton.column() < 0
                || expectedButton.data().length < 1 || expectedButton.data().length > 1024) throw new IllegalArgumentException("此按钮不是可核对的机器人分页回调");
        Target current = target(context, call(context, new TdApi.GetChat(chatId)), expected);
        var fresh = call(context, new TdApi.GetMessage(chatId, message));
        if (fresh == null || fresh.id != message || !owned(fresh, current)) throw new IllegalArgumentException("机器人按钮消息身份已变化，请重新读取");
        var matches = buttons(fresh).stream().filter(button -> button.row() == expectedButton.row() && button.column() == expectedButton.column()).toList();
        if (matches.size() != 1 || !sameButton(matches.getFirst(), expectedButton)) throw new IllegalArgumentException("机器人按钮已变化，请刷新后重新选择");
        // Dispatch only this verified callback; an uncertain answer is never replayed here.
        if(requestBoundary!=null)validateRecoveryBoundary(expected,requestBoundary,session);
        guard.run();
        var answer = call(context, new TdApi.GetCallbackQueryAnswer(chatId, message, new TdApi.CallbackQueryPayloadData(expectedButton.data())),invoked,guard);
        if (answer == null) throw new IllegalArgumentException("机器人翻页回执尚未确认，请刷新核对");
        check(context);
        var refusal=PAGE_REFUSAL.matcher(answer.text==null?"":answer.text.strip());
        if(refusal.matches()){
            long seconds=refusal.group(1)==null?60:Long.parseLong(refusal.group(1));
            if(seconds>0)throw new RetryableRefusal("机器人限制翻页频率，等待 "+seconds+" 秒后再试",TimeUnit.SECONDS.toMillis(seconds));
        }
    }
    /** Outgoing text is used only inside the protected recovery store, never in preview DTOs. */
    public String captureRequest(Target expected,String messageId,long session){
        if(messageId==null)return null;var context=context(session);
        target(context,call(context,new TdApi.GetChat(id(expected.chatId()))),expected);
        try{
            var message=call(context,new TdApi.GetMessage(id(expected.chatId()),id(messageId)));
            String text=message!=null&&message.id==id(messageId)&&outgoing(context,expected,message)?requestText(message):null;
            return text==null?null:io.github.telegramenhance.transfer.BotRecoveryStore.validateRequest(text);
        }catch(IllegalArgumentException unavailable){check(context);return null;}
    }
    /** Resolve a complete resource link before storing/replaying it; never send a link to another bot. */
    public String normalizeRecoveryRequest(Target expected,String value,long session){
        String text=io.github.telegramenhance.transfer.BotRecoveryStore.validateRequest(value);
        if(!text.matches("(?s)^[A-Za-z][A-Za-z0-9+.-]*://.*"))return text;
        var link=resourceLink(text);
        var context=context(session);target(context,call(context,new TdApi.SearchPublicChat(link.username())),expected);
        return "/start "+link.parameter();
    }
    private record ResourceLink(String username,String parameter){}
    private static ResourceLink resourceLink(String text){
        final URI uri;try{uri=URI.create(text);}catch(IllegalArgumentException invalid){throw new IllegalArgumentException("原资源链接格式无效");}
        String host=uri.getHost()==null?"":uri.getHost().toLowerCase(java.util.Locale.ROOT);
        boolean web="https".equalsIgnoreCase(uri.getScheme())&&List.of("t.me","telegram.me").contains(host);
        boolean tg="tg".equalsIgnoreCase(uri.getScheme())&&"resolve".equals(host);
        if((!web&&!tg)||uri.getUserInfo()!=null||uri.getPort()!=-1||uri.getFragment()!=null||uri.getRawQuery()==null)throw new IllegalArgumentException("请填写包含 start 资源编号的原资源链接");
        var query=new LinkedHashMap<String,String>();
        try{for(String part:uri.getRawQuery().split("&",-1)){
            var pair=part.split("=",2);if(pair.length!=2)throw new IllegalArgumentException();
            String key=java.net.URLDecoder.decode(pair[0],java.nio.charset.StandardCharsets.UTF_8),parameter=java.net.URLDecoder.decode(pair[1],java.nio.charset.StandardCharsets.UTF_8);
            if(query.putIfAbsent(key,parameter)!=null)throw new IllegalArgumentException();
        }}catch(IllegalArgumentException invalid){throw new IllegalArgumentException("原资源链接参数无效");}
        String username=web?(uri.getPath()==null?"":uri.getPath().replaceFirst("^/","").replaceFirst("/$","")):query.get("domain");
        String parameter=query.get("start");
        if(username==null||!username.matches("[A-Za-z][A-Za-z0-9_]{3,31}")||parameter==null||!parameter.matches("[A-Za-z0-9_-]{1,64}")
                ||!query.keySet().equals(web?java.util.Set.of("start"):java.util.Set.of("domain","start")))throw new IllegalArgumentException("请填写包含 start 资源编号的私聊资源链接");
        return new ResourceLink(username,parameter);
    }
    public String latestMessageId(Target expected,long session){
        var context=context(session);var messages=rawHistory(context,expected,1);long head=0;
        for(var message:messages){if(message.sendingState!=null)throw new IllegalArgumentException("机器人会话仍有待确认的发送，请稍后核对");head=Math.max(head,message.id);}return Long.toString(head);
    }
    public String confirmResourceRequest(Target expected,String text,String floor,long session){
        text=normalizeRecoveryRequest(expected,text,session);
        var context=context(session);String found=null;long boundary=Long.parseLong(floor);
        long cursor=0;
        for(;;){var messages=rawHistory(context,expected,cursor,50);long oldest=Long.MAX_VALUE;
            for(var message:messages){if(cursor>0&&message.id>=cursor)continue;oldest=Math.min(oldest,message.id);
                if(message.id>boundary&&outgoing(context,expected,message)&&text.equals(requestText(message))){
                    if(found!=null)throw new IllegalArgumentException("本次资源请求存在多个回执，请核对机器人会话");found=Long.toString(message.id);
                }
            }
            if(messages.length==0||oldest<=boundary||oldest==Long.MAX_VALUE)return found;
            cursor=oldest;
        }
    }
    /** Prove there is no newer outgoing request, including one hidden behind a long run of bot replies. */
    public void validateRecoveryBoundary(Target expected,String requestId,long session){
        var context=context(session);long boundary=id(requestId),cursor=0;
        for(;;){
            var messages=rawHistory(context,expected,cursor,50);
            if(messages.length==0)messages=rawHistory(context,expected,cursor,50);
            if(messages.length==0)return;
            long oldest=Long.MAX_VALUE;
            for(var message:messages){if(cursor>0&&message.id>=cursor)continue;oldest=Math.min(oldest,message.id);
                if(message.id>boundary&&message.isOutgoing&&message.senderId instanceof TdApi.MessageSenderUser sender&&context.account().equals(Long.toString(sender.userId)))
                    throw new IllegalArgumentException("机器人会话已切换到其他资源，不自动操作其他资源的分页");
            }
            if(oldest<=boundary)return;
            if(oldest==Long.MAX_VALUE)throw new IllegalArgumentException("机器人请求范围尚未核对完成，稍后继续");
            cursor=oldest;
        }
    }
    public static class RetryableRefusal extends DownloadFileReader.TemporarilyUnavailable{
        public RetryableRefusal(String message,long delay){super(message,delay);}
    }
    public static final class OperationNotInvoked extends RetryableRefusal{
        public OperationNotInvoked(RuntimeException cause){super("机器人操作尚未发出，准备读取暂未完成，稍后自动重试",cause instanceof DownloadFileReader.TemporarilyUnavailable wait?wait.minimumDelayMillis():0);initCause(cause);}
    }
    private static RetryableRefusal notInvoked(RuntimeException cause){return cause instanceof RetryableRefusal refused?refused:new OperationNotInvoked(cause);}
    public String sendResourceRequest(Target expected,String text,long session,Runnable guard){
        var invoked=new java.util.concurrent.atomic.AtomicBoolean();
        try{return sendResourceRequestNative(expected,text,session,guard,invoked);}
        catch(RuntimeException failure){if(!invoked.get())throw notInvoked(failure);throw failure;}
    }
    private String sendResourceRequestNative(Target expected,String text,long session,Runnable guard,java.util.concurrent.atomic.AtomicBoolean invoked){
        guard.run();text=normalizeRecoveryRequest(expected,text,session);var context=context(session);
        target(context,call(context,new TdApi.GetChat(id(expected.chatId()))),expected);
        var input=new TdApi.InputMessageText();input.text=new TdApi.FormattedText(text,new TdApi.TextEntity[0]);input.linkPreviewOptions=new TdApi.LinkPreviewOptions();input.linkPreviewOptions.isDisabled=true;
        var options=new TdApi.MessageSendOptions();options.paidMessageStarCount=0;options.disableNotification=true;
        var request=new TdApi.SendMessage();request.chatId=id(expected.chatId());request.options=options;request.inputMessageContent=input;
        var receipts=new java.util.concurrent.ArrayBlockingQueue<TdApi.Update>(64);
        try(var observation=gateway.observe(session,update->{
            if(update instanceof TdApi.UpdateMessageSendSucceeded success&&success.message!=null&&success.message.chatId==id(expected.chatId())
                ||update instanceof TdApi.UpdateMessageSendFailed failed&&failed.message!=null&&failed.message.chatId==id(expected.chatId()))receipts.offer(update);
        })){
            guard.run();check(context);var message=call(context,request,invoked,guard);
            if(message==null||message.chatId!=id(expected.chatId())||!message.isOutgoing)throw new IllegalArgumentException("资源请求回执待核对，不会重复发送");
            if(message.sendingState instanceof TdApi.MessageSendingStateFailed failed)throw new RetryableRefusal("资源请求未发送成功，稍后自动重试",retryDelay(failed.error,failed.retryAfter));
            if(outgoing(context,expected,message)&&text.equals(requestText(message)))return Long.toString(message.id);
            if(observation==null)return null;
            while(clock.getAsLong()<context.deadline()){
                guard.run();check(context);var update=receipts.poll(100,TimeUnit.MILLISECONDS);
                if(update instanceof TdApi.UpdateMessageSendSucceeded success&&success.oldMessageId==message.id){
                    if(!outgoing(context,expected,success.message)||!text.equals(requestText(success.message)))throw new IllegalArgumentException("资源请求正式回执身份不符");
                    return Long.toString(success.message.id);
                }
                if(update instanceof TdApi.UpdateMessageSendFailed failed&&failed.oldMessageId==message.id){
                    double after=failed.message.sendingState instanceof TdApi.MessageSendingStateFailed state?state.retryAfter:0;
                    throw new RetryableRefusal("资源请求未发送成功，稍后自动重试",retryDelay(failed.error,after));
                }
            }
            throw new IllegalArgumentException("资源请求正式回执待核对，不会重复发送");
        }catch(InterruptedException stopped){Thread.currentThread().interrupt();throw new IllegalArgumentException("资源请求核对已停止");}
        catch(RuntimeException failure){throw failure;}
        catch(Exception failure){throw new IllegalArgumentException("资源请求回执待核对");}
    }
    private static long retryDelay(TdApi.Error error,double after){
        long limit=8_640_000_000_000_000L,delay=Double.isFinite(after)&&after>0?(long)Math.min(limit,Math.ceil(after*1000)):0;
        if(error!=null&&error.code==429){
            var match=java.util.regex.Pattern.compile("(?:FLOOD_WAIT_|retry after |Retry after )(\\d+)").matcher(error.message==null?"":error.message);
            long required=300_000;
            if(match.find())required=new java.math.BigInteger(match.group(1)).multiply(java.math.BigInteger.valueOf(1000)).min(java.math.BigInteger.valueOf(limit)).longValue();
            delay=Math.max(delay,required);
        }return delay;
    }
    private TdApi.Message[] rawHistory(Context context,Target expected,int limit){
        return rawHistory(context,expected,0,limit);
    }
    private TdApi.Message[] rawHistory(Context context,Target expected,long cursor,int limit){
        target(context,call(context,new TdApi.GetChat(id(expected.chatId()))),expected);
        var result=call(context,new TdApi.GetChatHistory(id(expected.chatId()),cursor,0,limit,false));
        if(result==null||result.messages==null||result.messages.length>limit)throw new IllegalArgumentException("机器人请求回执未确认");
        for(var message:result.messages)if(message==null||message.chatId!=id(expected.chatId())||message.id<=0)throw new IllegalArgumentException("机器人请求回执身份不符");
        return result.messages;
    }
    private static boolean outgoing(Context context,Target target,TdApi.Message message){
        return message.chatId==id(target.chatId())&&message.isOutgoing&&!message.isChannelPost&&message.sendingState==null
            &&message.senderId instanceof TdApi.MessageSenderUser sender&&context.account().equals(Long.toString(sender.userId))
            &&message.selfDestructType==null&&message.selfDestructIn<=0&&message.ephemeralContent==null;
    }
    private static String requestText(TdApi.Message message){
        if(!(message.content instanceof TdApi.MessageText content)||content.text==null||content.text.text==null||content.text.text.isBlank()||content.text.text.length()>4096)return null;
        return content.text.text;
    }
    private Target target(Context context, TdApi.Chat chat, Target expected) {
        if (chat == null || chat.id <= 0 || chat.hasProtectedContent || !(chat.type instanceof TdApi.ChatTypePrivate type) || type.userId <= 0)
            throw new IllegalArgumentException("请选择可访问且允许保存内容的机器人私聊");
        if (expected != null && (!Long.toString(chat.id).equals(expected.chatId()) || !Long.toString(type.userId).equals(expected.botUserId())))
            throw new IllegalArgumentException("机器人会话身份已变化，请重新打开");
        var user = call(context, new TdApi.GetUser(type.userId));
        if (user == null || user.id != type.userId || !(user.type instanceof TdApi.UserTypeBot))
            throw new IllegalArgumentException("所选会话不是机器人私聊");
        // A title rename is not an identity change; retain the preview's already displayed label.
        return expected != null ? expected : new Target(Long.toString(chat.id), Long.toString(type.userId), chat.title == null ? "机器人" : chat.title);
    }
    private static boolean owned(TdApi.Message message, Target target) {
        return message != null && Long.toString(message.chatId).equals(target.chatId()) && message.id > 0
                && !message.isOutgoing && !message.isChannelPost
                && message.senderId instanceof TdApi.MessageSenderUser sender && Long.toString(sender.userId).equals(target.botUserId());
    }
    private static List<Button> buttons(TdApi.Message message) {
        if (!(message.replyMarkup instanceof TdApi.ReplyMarkupInlineKeyboard keyboard) || keyboard.rows == null) return List.of();
        var buttons = new ArrayList<Button>();
        if (keyboard.rows.length > 100) throw new IllegalArgumentException("机器人按钮过多，请在 Telegram 中缩小资源范围");
        for (int row = 0; row < keyboard.rows.length; row++) {
            var columns = keyboard.rows[row]; if (columns == null) continue;
            if (columns.length > 100 || buttons.size() + columns.length > 100) throw new IllegalArgumentException("机器人按钮过多，请在 Telegram 中缩小资源范围");
            for (int column = 0; column < columns.length; column++) {
                var button = columns[column]; if (button == null) continue;
                String text = button.text == null ? "" : button.text;
                boolean callback = button.type instanceof TdApi.InlineKeyboardButtonTypeCallback data && data.data != null && data.data.length > 0 && data.data.length <= 1024;
                buttons.add(new Button(row, column, text, callback ? "CALLBACK" : "UNSUPPORTED",
                        callback ? ((TdApi.InlineKeyboardButtonTypeCallback) button.type).data : null));
            }
        }
        return List.copyOf(buttons);
    }
    private static boolean sameButton(Button current, Button expected) {
        return Objects.equals(current.text(), expected.text()) && "CALLBACK".equals(current.type()) && Arrays.equals(current.data(), expected.data());
    }
    private static String source(String source) {
        if (source == null || source.isBlank() || source.length() > 2048) throw new IllegalArgumentException("请填写机器人 @用户名、链接或已有私聊ID");
        String value = source.trim();
        if (value.matches("[1-9][0-9]{0,18}")) { id(value); return value; }
        if (value.startsWith("@")) value = value.substring(1);
        else if (value.matches("(?s)^[A-Za-z][A-Za-z0-9+.-]*://.*")) {
            URI uri;
            try { uri = URI.create(value); } catch (IllegalArgumentException invalid) { throw new IllegalArgumentException("机器人链接格式无效"); }
            if(uri.getRawQuery()!=null)return resourceLink(value).username();
            if (!"https".equalsIgnoreCase(uri.getScheme()) || uri.getHost() == null || !List.of("t.me", "telegram.me").contains(uri.getHost().toLowerCase(java.util.Locale.ROOT)) || uri.getUserInfo() != null || uri.getPort() != -1
                    || uri.getQuery() != null || uri.getFragment() != null || !uri.getPath().matches("/[A-Za-z][A-Za-z0-9_]{3,31}/?"))
                throw new IllegalArgumentException("请填写机器人用户名或包含 start 资源编号的完整资源链接");
            value = uri.getPath().replace("/", "");
        }
        if (!value.matches("[A-Za-z][A-Za-z0-9_]{3,31}")) throw new IllegalArgumentException("机器人用户名格式无效");
        return value;
    }
    private static long id(String value) {
        if (value == null || !value.matches("[1-9][0-9]{0,18}")) throw new IllegalArgumentException("机器人消息或会话ID无效");
        try { return Long.parseLong(value); } catch (NumberFormatException invalid) { throw new IllegalArgumentException("机器人消息或会话ID超出范围"); }
    }
    private Context context(long session) {
        var context = new Context(account.get(), session, clock.getAsLong() + TimeUnit.SECONDS.toNanos(45)); check(context); return context;
    }
    private void check(Context context) {
        if (Thread.currentThread().isInterrupted() || !Objects.equals(context.account(), account.get()) || context.session() != generation.getAsLong())
            throw new IllegalArgumentException("账号或会话已变化，请重新打开机器人来源");
    }
    private <R extends TdApi.Object> R call(Context context, TdApi.Function<R> request) {
        return call(context,request,null,()->{});
    }
    private <R extends TdApi.Object> R call(Context context,TdApi.Function<R> request,java.util.concurrent.atomic.AtomicBoolean invoked,Runnable guard){
        check(context); long remaining = context.deadline() - clock.getAsLong();
        if (remaining <= 0) throw new IllegalArgumentException("机器人读取已达到本次时间限制，请手动刷新核对");
        try {
            var response=invoked==null?gateway.read(context.session(),request):gateway.dispatch(context.session(),request,()->{
                guard.run();check(context);if(context.deadline()-clock.getAsLong()<=0)throw new IllegalArgumentException("机器人操作准备已超时，尚未发出");invoked.set(true);
            });
            R result=response.get(Math.min(remaining,TimeUnit.SECONDS.toNanos(16)),TimeUnit.NANOSECONDS);check(context);return result;
        }
        catch (InterruptedException interrupted) { Thread.currentThread().interrupt(); throw new IllegalArgumentException("机器人操作已中断，请刷新核对，不会自动重复翻页"); }
        catch (java.util.concurrent.ExecutionException failure) {
            Throwable cause=failure.getCause();while(cause instanceof java.util.concurrent.CompletionException&&cause.getCause()!=null)cause=cause.getCause();
            if(cause instanceof it.tdlight.client.TelegramError error&&error.getErrorCode()==429){
                throw new RetryableRefusal("Telegram 暂时限制请求频率，已保留恢复位置",retryDelay(new TdApi.Error(429,error.getMessage()),0));
            }
            throw new IllegalArgumentException("机器人操作结果尚未确认，请刷新核对，不会自动重复翻页");
        }
        catch (java.util.concurrent.TimeoutException failure) { throw new IllegalArgumentException("机器人操作结果尚未确认，请刷新核对，不会自动重复翻页"); }
    }
}
