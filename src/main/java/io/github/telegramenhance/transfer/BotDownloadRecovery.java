package io.github.telegramenhance.transfer;

import io.github.telegramenhance.telegram.BotReader;
import io.github.telegramenhance.telegram.DownloadFileReader;
import io.github.telegramenhance.transfer.DownloadModels.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.function.LongSupplier;
import org.springframework.stereotype.Service;

/** One recovery lane per download task; durable intents precede every outbound operation. */
@Service
public final class BotDownloadRecovery {
    private final BotRecoveryStore store;private final BotReader reader;private final BotDownloadService previews;
    private final LongSupplier clock;private final long budget;
    private final tools.jackson.databind.json.JsonMapper json=tools.jackson.databind.json.JsonMapper.builder().build();
    public record Pending(String page,List<String> pages,List<String> files,String kind,boolean ended,String operationId){}
    @org.springframework.beans.factory.annotation.Autowired
    public BotDownloadRecovery(BotRecoveryStore store,BotReader reader,BotDownloadService previews){this(store,reader,previews,System::nanoTime,TimeUnit.MINUTES.toNanos(5));}
    BotDownloadRecovery(BotRecoveryStore store,BotReader reader,BotDownloadService previews,LongSupplier clock,long budget){this.store=store;this.reader=reader;this.previews=previews;this.clock=clock;this.budget=budget;}
    public BotRecoveryStore.Source source(Task task,Item item){return "BOT".equals(item.file().media().source())?store.source(task,item):null;}
    public boolean configured(Task task){return task.post().key().startsWith("bot:")&&store.configured(task);}
    public boolean recover(Task task,long session,Runnable check){
        if(!configured(task))return false;
        var parts=BotRecoveryStore.bot(task.post()).split(":");var target=new BotReader.Target(parts[1],parts[0],task.post().channelTitle());
        check.run();String text=store.request(task);var state=store.state(task);long deadline=clock.getAsLong()+budget;
        if("IDLE".equals(state.phase())){
            check.run();final String floor;
            try{floor=reader.latestMessageId(target,session);}catch(RuntimeException unavailable){check.run();throw temporary("机器人资源请求范围暂不可读取，稍后自动重试",unavailable);}
            check.run();store.claim(task,floor);
            // A timeout is an unknown outcome. REQUESTED is retained and reconciled on every later retry.
            try{String confirmed=reader.sendResourceRequest(target,text,session,check);if(confirmed!=null)store.confirm(task,confirmed);}
            catch(BotReader.RetryableRefusal refused){store.complete(task);check.run();throw refused;}
            catch(RuntimeException uncertain){check.run();throw temporary("机器人资源重取请求待核对，稍后自动检查原请求，不会重复发送",uncertain);}
        }
        BotDownloadService.View view=null;boolean boundaryVerified=false;
        while(clock.getAsLong()<deadline){
            check.run();state=store.state(task);
            if("REQUESTED".equals(state.phase())){
                final String confirmed;
                try{confirmed=reader.confirmResourceRequest(target,text,state.floorId(),session);}catch(RuntimeException unavailable){check.run();throw temporary("机器人原资源请求暂未核对完成，稍后自动核对，不重复发送",unavailable);}
                check.run();
                if(confirmed==null){pause(check);continue;}store.confirm(task,confirmed);state=store.state(task);
            }
            if(!boundaryVerified){
                try{reader.validateRecoveryBoundary(target,state.requestId(),session);}catch(RuntimeException unavailable){check.run();throw temporary("机器人原资源请求范围暂未核对完成，保留断点稍后核对",unavailable);}
                check.run();boundaryVerified=true;
            }
            try{
                if(view==null&&state.previewId()!=null){
                    try{view=await(previews.refresh(state.previewId()),check);}
                    catch(DownloadFileReader.TemporarilyUnavailable wait){throw wait;}
                    catch(IllegalArgumentException expired){check.run();}
                }
                if(view==null){view=await(previews.openRecovery(target.chatId(),state.requestId()),check);store.preview(task,view.id());}
                else view=await(previews.refresh(view.id()),check);
                var snapshot=await(previews.recoverySnapshot(view.id(),view.revision()),check);
                if(!Objects.equals(state.requestId(),snapshot.requestBoundary()))throw new DownloadFileReader.TemporarilyUnavailable("机器人会话已切换到其他资源，保留断点并等待原资源恢复");
                if(snapshot.post()!=null)store.saveSources(task,snapshot.post(),snapshot.files());check.run();
                int matched=store.matched(task);
                if(state.pendingSignature()!=null){
                    if(!"READY".equals(view.state())||!advanced(state.pendingSignature(),proof(task,view,snapshot))){
                        if(view.waitInfo()!=null&&view.waitInfo().timedOut())view=await(previews.waitForReply(view.id(),new BotDownloadService.WaitRequest(view.revision(),2,120)),check);
                        pause(check);continue;
                    }
                    store.pending(task,null);
                }
                long needed=task.items().stream().filter(item->!List.of("COMPLETED","SKIPPED_HISTORY").contains(item.state())).map(item->item.file().uniqueId()+":"+item.file().size()).distinct().count();
                if("READY".equals(view.state())&&(matched>=needed||"END".equals(view.paginationStatus()))){
                    store.complete(task);
                    if(matched==0)throw new DownloadFileReader.TemporarilyUnavailable("机器人已返回资源，但没有匹配到原任务的未完成文件；断点保留，稍后自动重试");
                    return true;
                }
                if("READY".equals(view.state())&&view.recommendedButtonId()!=null){
                    if(view.cooldownMs()>0){
                        // Sleep on the recovery lane, leaving the shared preview worker available.
                        if(view.cooldownMs()>=TimeUnit.NANOSECONDS.toMillis(deadline-clock.getAsLong()))
                            throw new DownloadFileReader.TemporarilyUnavailable("等待机器人翻页间隔，稍后继续采集",view.cooldownMs());
                        long resume=clock.getAsLong()+TimeUnit.MILLISECONDS.toNanos(view.cooldownMs());
                        while(clock.getAsLong()<resume)pause(check);
                        continue;
                    }
                    check.run();var proof=proof(task,view,snapshot);String intent=json.writeValueAsString(proof);store.pending(task,intent);
                    try{
                        var sent=previews.press(view.id(),new BotDownloadService.Press(proof.operationId(),view.revision(),view.recommendedButtonId(),2,120),check);
                        sent.whenComplete((ignored,failure)->{Throwable cause=failure;while(cause instanceof CompletionException&&cause.getCause()!=null)cause=cause.getCause();if(cause instanceof BotReader.RetryableRefusal)store.clearPending(task,intent);});
                        view=await(sent,check);
                    }
                    catch(BotReader.RetryableRefusal refused){store.clearPending(task,intent);throw refused;}
                }else if(view.waitInfo()!=null&&view.waitInfo().timedOut()){
                    view=await(previews.waitForReply(view.id(),new BotDownloadService.WaitRequest(view.revision(),2,120)),check);
                }
            }catch(BotReader.RetryableRefusal refused){throw refused;}
            catch(DownloadFileReader.TemporarilyUnavailable temporary){throw temporary;}
            catch(DownloadFileStore.Stopped stopped){throw stopped;}
            catch(IllegalArgumentException waiting){check.run();view=null;}
            pause(check);
        }
        check.run();state=store.state(task);
        // A confirmed request with no usable reply is an unsuccessful attempt.
        // Unknown sends/callbacks retain their journal and cannot be replayed here.
        if("COLLECTING".equals(state.phase())&&state.previewId()==null&&state.pendingSignature()==null&&store.matched(task)==0){
            store.complete(task);
            throw new DownloadFileReader.TemporarilyUnavailable("机器人未返回可识别的资源分页，请核对原资源入口；保留断点，按重试间隔重新请求");
        }
        throw new DownloadFileReader.TemporarilyUnavailable("正在自动重新获取机器人资源，已保存采集位置与文件断点，稍后继续");
    }
    private Pending proof(Task task,BotDownloadService.View view,BotDownloadService.RecoverySnapshot snapshot){
        var wanted=new HashSet<String>();for(var item:task.items())wanted.add(item.file().uniqueId()+":"+item.file().size()+":"+item.file().media().type());
        var files=new TreeSet<String>();for(var file:snapshot.files()){String key=file.uniqueId()+":"+file.size()+":"+file.media().type();if(wanted.contains(key))files.add(key);}
        var pages=new TreeSet<String>();String kind="NEXT";
        for(var message:view.messages())if(Objects.equals(message.id(),view.controlMessageId()))for(var button:message.buttons()){
            if(button.id().equals(view.recommendedButtonId()))kind=button.kind();
            if("PAGE".equals(button.kind())){String digits=java.text.Normalizer.normalize(button.text(),java.text.Normalizer.Form.NFKC).replaceAll("[^0-9]","");if(!digits.isEmpty())pages.add(new java.math.BigInteger(digits).toString());}
        }
        return new Pending(view.currentPage()==null?null:view.currentPage().toString(),List.copyOf(pages),List.copyOf(files),kind,"END".equals(view.paginationStatus()),UUID.randomUUID().toString());
    }
    private boolean advanced(String saved,Pending now){
        final Pending old;try{old=json.readValue(saved,Pending.class);}catch(RuntimeException invalid){return false;}
        if(old==null||old.files()==null||old.pages()==null)return false;
        if(now.page()!=null&&old.page()!=null&&new java.math.BigInteger(now.page()).compareTo(new java.math.BigInteger(old.page()))>0)return true;
        if(now.files().stream().anyMatch(key->!old.files().contains(key)))return true;
        if(now.ended()&&!old.ended())return true;
        if("WINDOW".equals(old.kind())&&!old.pages().isEmpty()&&!now.pages().isEmpty()){
            var previous=old.pages().stream().map(java.math.BigInteger::new).max(java.util.Comparator.naturalOrder()).orElseThrow();
            return now.pages().stream().map(java.math.BigInteger::new).max(java.util.Comparator.naturalOrder()).orElseThrow().compareTo(previous)>0;
        }return false;
    }
    private static DownloadFileReader.TemporarilyUnavailable temporary(String message,RuntimeException cause){return new DownloadFileReader.TemporarilyUnavailable(message,cause instanceof DownloadFileReader.TemporarilyUnavailable wait?wait.minimumDelayMillis():0);}
    private static void pause(Runnable check){check.run();try{Thread.sleep(200);}catch(InterruptedException stopped){Thread.currentThread().interrupt();throw new DownloadFileStore.Stopped();}check.run();}
    private static <T>T await(CompletableFuture<T> future,Runnable check){for(;;){check.run();try{return future.get(200,TimeUnit.MILLISECONDS);}catch(TimeoutException waiting){}catch(InterruptedException stopped){Thread.currentThread().interrupt();throw new DownloadFileStore.Stopped();}catch(ExecutionException failed){if(failed.getCause() instanceof RuntimeException runtime)throw runtime;throw new IllegalArgumentException("机器人资源重取未完成");}}}
}
