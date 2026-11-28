package io.github.telegramenhance.telegram;

import static org.junit.jupiter.api.Assertions.*;
import io.github.telegramenhance.library.ResourceModels.*;
import io.github.telegramenhance.transfer.DownloadModels.*;
import it.tdlight.client.TelegramError;
import it.tdlight.jni.TdApi;
import java.util.*;
import java.util.concurrent.*;
import org.junit.jupiter.api.Test;

class BotExpiredSourceRecoveryTest {
    @Test void anExpiredPersistentHandleAndDeletedMessageRequireAutomaticReacquisition(){
        var ref=new MessageRef("71","101",null);var media=new Media("1:71:101:0",ref,"BOT","DOCUMENT","file.bin",11,"");
        var post=new Post("bot:72:71:100","1","71","bot","100","title","",null,List.of(ref),List.of(media),null,null,List.of(),false,"PARTIAL",List.of());
        var frozen=new FrozenFile(media,"stable",11,"file.bin",new BotFileReference(7,"old-persistent-reference"));
        var reader=new DownloadFileReader(new DownloadFileReader.Gateway(){
            @SuppressWarnings("unchecked")public <R extends TdApi.Object>CompletableFuture<R>read(long session,TdApi.Function<R> query){
                if(query instanceof TdApi.GetChat){var chat=new TdApi.Chat();chat.id=71;chat.type=new TdApi.ChatTypePrivate(72);return CompletableFuture.completedFuture((R)chat);}
                if(query instanceof TdApi.GetUser){var user=new TdApi.User();user.id=72;user.type=new TdApi.UserTypeBot();return CompletableFuture.completedFuture((R)user);}
                if(query instanceof TdApi.GetFile)return CompletableFuture.failedFuture(new TelegramError(new TdApi.Error(400,"Unknown file")));
                if(query instanceof TdApi.GetRemoteFile)return CompletableFuture.failedFuture(new TelegramError(new TdApi.Error(400,"FILE_REFERENCE_0_EXPIRED")));
                if(query instanceof TdApi.GetMessage)return CompletableFuture.failedFuture(new TelegramError(new TdApi.Error(404,"Message not found")));
                throw new AssertionError("Unexpected operation "+query.getClass().getSimpleName());
            }
        },()->"1",()->1L);
        assertThrows(DownloadFileReader.SourceRefreshRequired.class,()->reader.resolve(post,frozen,1));
    }
}
