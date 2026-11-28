package io.github.telegramenhance.transfer;

import io.github.telegramenhance.library.ResourceModels.Post;
import io.github.telegramenhance.security.SecretProtector;
import io.github.telegramenhance.storage.Database;
import io.github.telegramenhance.transfer.DownloadModels.*;
import java.sql.*;
import java.util.*;
import org.springframework.stereotype.Service;
import tools.jackson.databind.json.JsonMapper;

/** Account/task-scoped replay intents and replacement sources; never changes target checkpoints. */
@Service
public final class BotRecoveryStore {
    private final Database database;private final SecretProtector secrets;
    private final JsonMapper json=JsonMapper.builder().build();
    public BotRecoveryStore(Database database,SecretProtector secrets){this.database=database;this.secrets=secrets;}
    public record State(String phase,String floorId,String requestId,String previewId,String pendingSignature){@Override public String toString(){return "BotRecoveryState["+phase+"]";}}
    public record Source(Post post,FrozenFile file){@Override public String toString(){return "RefreshedBotSource[redacted]";}}
    public static final class ResourceRequestRequired extends IllegalArgumentException{
        public ResourceRequestRequired(){super("机器人资源入口缺少资源编号，请在任务详情补填原资源链接或完整口令；已下载的文件和断点保留");}
    }
    public String protect(String request){return request==null||request.isBlank()?null:secrets.protect(validateRequest(request));}
    public static String validateRequest(String request){
        if(request==null||request.isBlank()||request.length()>4096||request.indexOf('\0')>=0)throw new IllegalArgumentException("资源口令应为1至4096个字符");
        String value=request.strip();
        if(value.matches("(?i)/start(?:@[A-Za-z][A-Za-z0-9_]{3,31})?"))throw new ResourceRequestRequired();
        return value;
    }
    void attach(Connection c,Task task,String cipher)throws SQLException{
        if(cipher==null)return;bot(task.post());
        sql(c,"INSERT OR IGNORE INTO bot_download_recovery(task_id,account_id,request_cipher) VALUES(?,?,?)",task.id(),task.accountId(),cipher);
    }
    public boolean configured(Task task){return state(task)!=null;}
    public String request(Task task){return database.read(c->{try(var q=c.prepareStatement("SELECT request_cipher FROM bot_download_recovery WHERE task_id=? AND account_id=?")){
        q.setString(1,task.id());q.setString(2,task.accountId());try(var r=q.executeQuery()){return r.next()?validateRequest(secrets.unprotect(r.getString(1))):null;}
    }});}
    public State state(Task task){return database.read(c->{try(var q=c.prepareStatement("SELECT phase,floor_id,request_id,preview_id,pending_signature FROM bot_download_recovery WHERE task_id=? AND account_id=?")){
        q.setString(1,task.id());q.setString(2,task.accountId());try(var r=q.executeQuery()){return r.next()?new State(r.getString(1),r.getString(2),r.getString(3),r.getString(4),r.getString(5)):null;}
    }});}
    public void claim(Task task,String floor){
        if(floor==null||!floor.matches("0|[1-9][0-9]{0,18}"))throw new IllegalArgumentException("机器人回复边界无效");
        database.write(c->{active(c,task);
            if(sql(c,"UPDATE bot_download_recovery SET phase='REQUESTED',floor_id=?,request_id=NULL,preview_id=NULL,pending_signature=NULL WHERE task_id=? AND account_id=? AND phase='IDLE'",floor,task.id(),task.accountId())!=1)
                throw new IllegalArgumentException("原资源请求仍待核对，不会重复发送");return null;});
    }
    public void confirm(Task task,String requestId){change(task,"UPDATE bot_download_recovery SET phase='COLLECTING',request_id=? WHERE task_id=? AND account_id=? AND phase='REQUESTED'",requestId);}
    public void preview(Task task,String preview){change(task,"UPDATE bot_download_recovery SET preview_id=? WHERE task_id=? AND account_id=?",preview);}
    public void pending(Task task,String signature){change(task,"UPDATE bot_download_recovery SET pending_signature=? WHERE task_id=? AND account_id=?",signature);}
    public void clearPending(Task task,String expected){database.write(c->{sql(c,"UPDATE bot_download_recovery SET pending_signature=NULL WHERE task_id=? AND account_id=? AND pending_signature=?",task.id(),task.accountId(),expected);return null;});}
    public void complete(Task task){database.write(c->{sql(c,"UPDATE bot_download_recovery SET phase='IDLE',request_id=NULL,preview_id=NULL,pending_signature=NULL WHERE task_id=? AND account_id=?",task.id(),task.accountId());return null;});}
    public void replaceRequest(Task task,String request){replaceRequest(task,request,()->{});}
    /** Replacing a recipe never resumes a task or changes its file checkpoints. */
    public void replaceRequest(Task task,String request,Runnable guard){
        bot(task.post());String cipher=secrets.protect(validateRequest(request));
        database.write(c->{guard.run();
            try(var q=c.prepareStatement("SELECT 1 FROM download_tasks t WHERE task_id=? AND account_id=? AND state IN('PAUSED','FAILED') AND NOT EXISTS(SELECT 1 FROM download_task_deletions d WHERE d.task_id=t.task_id AND d.account_id=t.account_id)")){
                q.setString(1,task.id());q.setString(2,task.accountId());try(var r=q.executeQuery()){if(!r.next())throw new IllegalArgumentException("请等待任务停止后再修改资源入口");}
            }
            sql(c,"INSERT INTO bot_download_recovery(task_id,account_id,request_cipher) VALUES(?,?,?) ON CONFLICT(task_id) DO UPDATE SET request_cipher=excluded.request_cipher,phase='IDLE',floor_id='0',request_id=NULL,preview_id=NULL,pending_signature=NULL",task.id(),task.accountId(),cipher);
            sql(c,"DELETE FROM bot_download_sources WHERE task_id=? AND account_id=?",task.id(),task.accountId());guard.run();return null;
        });
    }
    private void change(Task task,String query,String value){database.write(c->{sql(c,query,value,task.id(),task.accountId());return null;});}
    private static void active(Connection c,Task task)throws SQLException{
        try(var q=c.prepareStatement("SELECT 1 FROM download_tasks t WHERE task_id=? AND account_id=? AND state IN('QUEUED','RUNNING') AND pause_requested=0 AND NOT EXISTS(SELECT 1 FROM download_task_deletions d WHERE d.task_id=t.task_id)")){
            q.setString(1,task.id());q.setString(2,task.accountId());try(var r=q.executeQuery()){if(!r.next())throw new IllegalArgumentException("任务已停止，不再请求机器人资源");}
        }
    }
    public int saveSources(Task task,Post post,List<FrozenFile> files){
        if(!task.accountId().equals(post.accountId())||!bot(task.post()).equals(bot(post)))throw new IllegalArgumentException("新资源不属于原账号和机器人");
        var wanted=new HashMap<String,FrozenFile>();for(var item:task.items())if(!List.of("COMPLETED","SKIPPED_HISTORY").contains(item.state()))wanted.put(key(item.file()),item.file());
        return database.write(c->{int count=0;for(var fresh:files){
            var old=wanted.get(key(fresh));if(old==null||!old.media().type().equals(fresh.media().type()))continue;
            validate(post,fresh);
            var compact=new Post(post.key(),post.accountId(),post.channelId(),post.channelTitle(),post.mainMessageId(),post.title(),"",post.albumId(),List.of(fresh.media().message()),List.of(fresh.media()),null,null,List.of(),false,"PARTIAL",List.of());
            sql(c,"INSERT INTO bot_download_sources VALUES(?,?,?,?,?,?,(SELECT request_id FROM bot_download_recovery WHERE task_id=?)) ON CONFLICT(task_id,unique_id,size) DO UPDATE SET post_json=excluded.post_json,file_json=excluded.file_json,request_id=excluded.request_id WHERE bot_download_sources.file_json<>excluded.file_json OR bot_download_sources.request_id IS NOT excluded.request_id",task.id(),task.accountId(),fresh.uniqueId(),fresh.size(),json.writeValueAsString(compact),json.writeValueAsString(fresh),task.id());count++;
        }return count;});
    }
    public int matched(Task task){return database.read(c->{try(var q=c.prepareStatement("""
        SELECT count(*) FROM (
            SELECT s.unique_id,s.size FROM bot_download_sources s
            JOIN bot_download_recovery r ON r.task_id=s.task_id AND r.account_id=s.account_id AND r.request_id=s.request_id
            JOIN download_items i ON i.task_id=s.task_id AND i.unique_id=s.unique_id AND i.size=s.size
                AND json_extract(i.spec_json,'$.media.type')=json_extract(s.file_json,'$.media.type')
            WHERE s.task_id=? AND s.account_id=? AND i.state NOT IN('COMPLETED','SKIPPED_HISTORY') GROUP BY s.unique_id,s.size)
        """)){
        q.setString(1,task.id());q.setString(2,task.accountId());try(var r=q.executeQuery()){return r.next()?r.getInt(1):0;}
    }});}
    public Source source(Task task,Item item){return database.read(c->{try(var q=c.prepareStatement("SELECT post_json,file_json FROM bot_download_sources WHERE task_id=? AND account_id=? AND unique_id=? AND size=?")){
        q.setString(1,task.id());q.setString(2,task.accountId());q.setString(3,item.file().uniqueId());q.setLong(4,item.file().size());try(var r=q.executeQuery()){
            if(!r.next())return null;var post=json.readValue(r.getString(1),Post.class);var file=json.readValue(r.getString(2),FrozenFile.class);
            if(!task.accountId().equals(post.accountId())||!bot(task.post()).equals(bot(post))||!key(item.file()).equals(key(file))||!item.file().media().type().equals(file.media().type()))throw new IllegalArgumentException("恢复来源身份无法确认");
            validate(post,file);return new Source(post,file);
        }
    }});}
    private static String key(FrozenFile file){return file.uniqueId()+":"+file.size();}
    public static String bot(Post post){
        var parts=post.key().split(":",-1);
        if(parts.length!=4||!"bot".equals(parts[0])||!parts[1].matches("[1-9][0-9]{0,18}")||!parts[2].equals(post.channelId())||!parts[3].equals(post.mainMessageId()))throw new IllegalArgumentException("不是可恢复的原机器人资源");
        return parts[1]+":"+parts[2];
    }
    private static void validate(Post post,FrozenFile file){
        var media=file.media();var ref=media.message();
        if(!"BOT".equals(media.source())||ref==null||!post.channelId().equals(ref.chatId())||!media.key().equals(post.accountId()+":"+ref.chatId()+":"+ref.messageId()+":0")||!post.mainMessages().contains(ref)
            ||file.uniqueId()==null||file.uniqueId().isBlank()||file.size()<=0||file.size()!=media.size()||file.botReference()==null||file.botReference().fileId()<=0)throw new IllegalArgumentException("新文件的完整归属无法确认");
    }
    private static int sql(Connection c,String query,Object...args)throws SQLException{try(var q=c.prepareStatement(query)){for(int i=0;i<args.length;i++)q.setObject(i+1,args[i]);return q.executeUpdate();}}
}
