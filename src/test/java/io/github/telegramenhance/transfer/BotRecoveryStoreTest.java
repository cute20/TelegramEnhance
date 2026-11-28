package io.github.telegramenhance.transfer;

import static org.junit.jupiter.api.Assertions.*;
import io.github.telegramenhance.config.AppPaths;
import io.github.telegramenhance.library.ResourceModels.*;
import io.github.telegramenhance.security.SecretProtector;
import io.github.telegramenhance.storage.Database;
import io.github.telegramenhance.transfer.DownloadModels.*;
import java.nio.file.Path;
import java.util.*;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class BotRecoveryStoreTest {
    @Test void currentBotFilesCanBeQueuedWithoutInventingARecoveryRequest(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            for(String request:new String[]{null,"","  "}){
                String operation=UUID.randomUUID().toString();
                var task=repo.createBot("1",operation,"f",post(original),directory.resolve("out"),List.of(original),store,request);
                assertEquals("QUEUED",task.state());assertNotNull(repo.byOperation("1",operation));assertFalse(store.configured(task));
                assertNull(store.request(task));assertEquals("stable",task.items().getFirst().file().uniqueId());
            }
        }
    }
    @Test void aHomeMenuCommandCannotBeStoredAsAnAutomaticResourceEntrance(){
        assertThrows(IllegalArgumentException.class,()->BotRecoveryStore.validateRequest("/start"));
        assertThrows(IllegalArgumentException.class,()->BotRecoveryStore.validateRequest("/start@sample_bot"));
        assertEquals("/start resource",BotRecoveryStore.validateRequest("/start resource"));
    }
    @Test void correctingTheEntrancePreservesTheCheckpointAndKeepsAManualPause(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start wrong");
            store.claim(task,"150");store.confirm(task,"151");store.preview(task,"stale-preview");
            db.write(c->{try(var q=c.prepareStatement("UPDATE download_items SET written_bytes=5 WHERE task_id=?")){q.setString(1,task.id());q.executeUpdate();}return null;});
            repo.pause("1",task.id());store.replaceRequest(task,"/start correct");
            assertEquals("/start correct",store.request(task));assertEquals("IDLE",store.state(task).phase());assertNull(store.state(task).previewId());
            var saved=repo.task("1",task.id());assertEquals("PAUSED",saved.state());assertTrue(saved.pauseRequested());assertEquals(5,saved.items().getFirst().writtenBytes());
            assertEquals(1,repo.list("1",20,0).size());
        }
    }
    @Test void anActiveOrDeletedTaskCannotHaveItsRecoveryJournalReplaced(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start original");
            repo.next("1");assertThrows(IllegalArgumentException.class,()->store.replaceRequest(task,"/start other"));assertEquals("/start original",store.request(task));
            repo.finishState("1",task.id(),"PAUSED",null);repo.deletePausedStandalone("1",task.id(),()->{});
            assertThrows(IllegalArgumentException.class,()->store.replaceRequest(task,"/start other"));
        }
    }
    @TempDir Path directory;
    private final SecretProtector secrets=new SecretProtector(){public String protect(String text){return "sealed:"+Base64.getEncoder().encodeToString(text.getBytes(java.nio.charset.StandardCharsets.UTF_8));}public String unprotect(String text){return new String(Base64.getDecoder().decode(text.substring(7)),java.nio.charset.StandardCharsets.UTF_8);}};
    private static FrozenFile file(String message,String unique,long size){var ref=new MessageRef("71",message,null);var media=new Media("1:71:"+message+":0",ref,"BOT","DOCUMENT","file.bin",size,"");return new FrozenFile(media,unique,size,"file.bin",new BotFileReference(7,"private-reference"));}
    private static Post post(FrozenFile file){return new Post("bot:72:71:100","1","71","bot","100","title","",null,List.of(file.media().message()),List.of(file.media()),null,null,List.of(),false,"PARTIAL",List.of());}
    @Test void replayIntentAndMatchedSourcesSurviveRestartWithoutChangingTheOriginalFileCheckpoint(){
        String id;var original=file("101","stable",11);var fresh=file("201","stable",11);
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start private-token");id=task.id();
            assertEquals("/start private-token",store.request(task));
            store.claim(task,"150");assertEquals("REQUESTED",store.state(task).phase());
            store.confirm(task,"151");store.pending(task,"page-one");
            assertEquals(1,store.saveSources(task,post(fresh),List.of(fresh)));
            assertEquals("201",store.source(task,task.items().getFirst()).file().media().message().messageId());
            assertEquals("101",repo.task("1",id).items().getFirst().file().media().message().messageId());
            String cipher=db.read(c->{try(var q=c.prepareStatement("SELECT request_cipher FROM bot_download_recovery WHERE task_id=?")){q.setString(1,id);try(var r=q.executeQuery()){assertTrue(r.next());return r.getString(1);}}});assertFalse(cipher.contains("private-token"));
        }
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var task=repo.task("1",id);
            assertEquals("COLLECTING",store.state(task).phase());assertEquals("page-one",store.state(task).pendingSignature());
            assertThrows(IllegalArgumentException.class,()->store.claim(task,"999"));
            assertNotNull(store.source(task,task.items().getFirst()));
            assertFalse(store.state(task).toString().contains("private-token"));
        }
    }
    @Test void matchingNeverUsesFileNamesOrAcceptsAnotherBotAccountSizeOrType(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start x");
            assertEquals(0,store.saveSources(task,post(file("201","different",11)),List.of(file("201","different",11))));
            assertEquals(0,store.saveSources(task,post(file("201","stable",12)),List.of(file("201","stable",12))));
            var p=post(file("201","stable",11));var wrong=new Post("bot:73:71:100",p.accountId(),p.channelId(),p.channelTitle(),p.mainMessageId(),p.title(),p.text(),p.albumId(),p.mainMessages(),p.mainMedia(),null,null,List.of(),false,"PARTIAL",List.of());
            assertThrows(IllegalArgumentException.class,()->store.saveSources(task,wrong,List.of(file("201","stable",11))));
            assertNull(store.source(task,task.items().getFirst()));
        }
    }
    @Test void manuallyStoppedOrDeletedTasksCannotClaimAnotherReplay(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start x");
            repo.pause("1",task.id());assertThrows(IllegalArgumentException.class,()->store.claim(task,"150"));
            repo.deletePausedStandalone("1",task.id(),()->{});assertThrows(IllegalArgumentException.class,()->store.claim(task,"150"));
        }
    }
    @Test void aFailedRecipeCommitCannotLeaveADownloadQueuedWithoutItsRecoveryRequest(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);String operation=UUID.randomUUID().toString();
            db.write(c->{try(var s=c.createStatement()){s.execute("CREATE TRIGGER fail_recovery BEFORE INSERT ON bot_download_recovery BEGIN SELECT RAISE(ABORT,'test'); END");}return null;});
            assertThrows(RuntimeException.class,()->repo.createBot("1",operation,"f",post(original),directory.resolve("out"),List.of(original),store,"/start x"));
            assertNull(repo.byOperation("1",operation));
        }
    }
    @Test void completedFilesDoNotInflateTheCurrentRecoveryMatchCount(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var a=file("101","stable-a",11);var b=file("102","stable-b",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(a),directory.resolve("out"),List.of(a,b),store,"/start x");
            store.claim(task,"150");store.confirm(task,"151");var fresh=file("201","stable-a",11);store.saveSources(task,post(fresh),List.of(fresh));assertEquals(1,store.matched(task));
            db.write(c->{try(var q=c.prepareStatement("UPDATE download_items SET state='COMPLETED' WHERE task_id=? AND unique_id='stable-a'")){q.setString(1,task.id());q.executeUpdate();}return null;});
            assertEquals(0,store.matched(repo.task("1",task.id())));
        }
    }
    @Test void aLateProvenRefusalCannotClearANewerCallbackIntent(){
        try(var db=new Database(new AppPaths(directory.resolve("data")))){
            var repo=new DownloadRepository(db);var store=new BotRecoveryStore(db,secrets);var original=file("101","stable",11);
            var task=repo.createBot("1",UUID.randomUUID().toString(),"f",post(original),directory.resolve("out"),List.of(original),store,"/start x");
            store.pending(task,"operation-a");store.pending(task,"operation-b");store.clearPending(task,"operation-a");assertEquals("operation-b",store.state(task).pendingSignature());
            store.clearPending(task,"operation-b");assertNull(store.state(task).pendingSignature());
        }
    }
}
